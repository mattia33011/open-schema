//! Introspection (SPEC §5.2): the catalog becomes Schema SQL text, read by the same parser as the
//! Project, so a database and a Project that agree end up with the same canonical model.
//! Extension-owned objects and `pg_*` / `information_schema` are left out.

use crate::connect::{error_text, Link, Reader};
use open_schema_core::compare::{Attached, PlainTable};
use open_schema_core::datasource::{included, Datasource};
use open_schema_core::model::{FunctionRights, Opaque, QName, Schema, Severity, Table};
use open_schema_core::sql::pg::{literal, quote_ident, quote_qname};
use open_schema_core::sql::read::{object_name, Item};
use open_schema_core::sql::{assemble, parse_file};
use open_schema_db::driver::ReadSchema;
use std::collections::HashMap;
use tokio_postgres::{Row, Transaction};

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub schemas: Vec<SchemaRow>,
    /// `(name, schema)`.
    pub extensions: Vec<(String, String)>,
    pub types: Vec<TypeRow>,
    pub sequences: Vec<SequenceRow>,
    /// Tables, partitioned tables, views and materialized views.
    pub relations: Vec<Relation>,
    /// Before 16 there is no `SET STORAGE DEFAULT`.
    pub old_storage: bool,
    /// `pg_get_functiondef` of functions and procedures.
    pub functions: Vec<(QName, String)>,
    /// Their owner and privileges, in the same order.
    pub function_rights: Vec<FunctionRights>,
    /// The owner of each type.
    pub type_owners: Vec<(QName, String)>,
    /// `(object, COMMENT ON)` of the functions and the types.
    pub comments: Vec<(QName, String)>,
}

#[derive(Clone, Debug)]
pub struct SchemaRow {
    pub name: String,
    pub comment: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TypeRow {
    pub name: QName,
    pub kind: TypeKind,
}

#[derive(Clone, Debug)]
pub enum TypeKind {
    Enum(Vec<String>),
    Domain { base: String, collation: Option<QName>, default: Option<String>, not_null: bool, /** `(name, pg_get_constraintdef)` */ checks: Vec<(String, String)> },
    /// `(attribute, type, collation)`.
    Composite(Vec<(String, String, Option<QName>)>),
    /// `multirange`: only a name that PostgreSQL would not give.
    Range { subtype: String, multirange: Option<String> },
}

#[derive(Clone, Debug)]
pub struct SequenceRow {
    pub name: QName,
    pub data_type: String,
    /// `start, increment, min, max, cache` as numbers in text.
    pub numbers: [String; 5],
    pub cycle: bool,
    pub unlogged: bool,
    pub owner: String,
    /// `(table, column)` for a serial column.
    pub owned_by: Option<(QName, String)>,
}

#[derive(Clone, Debug)]
pub struct View {
    pub materialized: bool,
    pub options: Option<String>,
    pub query: String,
}

#[derive(Clone, Debug)]
pub struct Relation {
    pub name: QName,
    pub unlogged: bool,
    pub owner: String,
    pub comment: Option<String>,
    pub partition_by: Option<String>,
    /// `(parent, pg_get_expr(relpartbound))`.
    pub partition_of: Option<(QName, String)>,
    pub view: Option<View>,
    pub columns: Vec<ColumnRow>,
    pub constraints: Vec<ConstraintRow>,
    /// `pg_get_indexdef` of the indexes that back no constraint.
    pub indexes: Vec<String>,
    /// Of a partition: the keys and indexes that belong to those of its parent, `(name, statement)`.
    pub from_parent: Vec<(String, String)>,
    /// Of these, the indexes with a name that PostgreSQL did not give.
    pub named_pieces: Vec<String>,
    /// `pg_get_triggerdef`, each with what disables it.
    pub triggers: Vec<String>,
    pub grants: Vec<GrantRow>,
    /// `CREATE POLICY`, `CREATE RULE` and `CREATE STATISTICS` statements.
    pub policies: Vec<String>,
    /// `ROW LEVEL SECURITY` is on, and also for the owner of the table.
    pub row_security: (bool, bool),
    /// What the model does not have. A table with any of these is kept as text.
    pub options: TableOptions,
}

#[derive(Clone, Debug, Default)]
pub struct TableOptions {
    /// `OF type`.
    pub of_type: Option<String>,
    pub inherits: Vec<QName>,
    pub access_method: Option<String>,
    /// `name=value`, those of the TOAST table included.
    pub with: Vec<String>,
    pub tablespace: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ColumnRow {
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    /// `attidentity`: `a`, `d` or empty.
    pub identity: String,
    /// `attgenerated`: `s`, `v` or empty; then `default` holds the generation expression.
    pub generated: String,
    pub default: Option<String>,
    pub collation: Option<QName>,
    pub comment: Option<String>,
    /// Only what differs from the default: the options of the identity sequence, `STORAGE`, `COMPRESSION`.
    pub sequence: Option<String>,
    pub storage: Option<String>,
    /// The storage of its type.
    pub usual_storage: String,
    pub compression: Option<String>,
    /// It comes from a parent of `INHERITS`, and the table does not define it too.
    pub inherited: bool,
    /// Its `NOT NULL` is `NO INHERIT`.
    pub no_inherit: bool,
    /// Its `NOT NULL` is `NOT VALID`.
    pub not_valid: bool,
    /// The name of its `NOT NULL`, if it is not the one that PostgreSQL gives.
    pub not_null_name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ConstraintRow {
    pub name: String,
    /// `contype`: `p`, `u`, `c`, `x` or `f`.
    pub kind: char,
    pub def: String,
    /// As for columns.
    pub inherited: bool,
    /// `WITH (…)` and tablespace of the index behind a primary key or a unique constraint.
    pub storage: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GrantRow {
    /// `None` = PUBLIC.
    pub role: Option<String>,
    pub privileges: Vec<String>,
}

fn collation(c: &QName) -> String {
    if c.schema == "pg_catalog" { quote_ident(&c.name) } else { quote_qname(c) }
}

fn column_def(c: &ColumnRow) -> String {
    let storage = c.storage.iter().map(|s| format!(" STORAGE {s}")).chain(c.compression.iter().map(|m| format!(" COMPRESSION {m}")));
    format!("{} {}{}{}", quote_ident(&c.name), c.data_type, storage.collect::<String>(), column_rest(c))
}

fn not_null_name(c: &ColumnRow) -> String {
    c.not_null_name.as_ref().map(|n| format!("CONSTRAINT {} ", quote_ident(n))).unwrap_or_default()
}

fn column_rest(c: &ColumnRow) -> String {
    let mut s = String::new();
    if let Some(co) = &c.collation {
        s += &format!(" COLLATE {}", collation(co));
    }
    match (c.identity.as_str(), c.generated.as_str(), &c.default) {
        ("a" | "d", ..) => {
            s += &format!(" GENERATED {} AS IDENTITY", if c.identity == "a" { "ALWAYS" } else { "BY DEFAULT" });
            s += &c.sequence.as_ref().map(|o| format!(" ({o})")).unwrap_or_default();
        }
        (_, "s" | "v", Some(e)) => s += &format!(" GENERATED ALWAYS AS ({e}) {}", if c.generated == "s" { "STORED" } else { "VIRTUAL" }),
        (_, _, Some(e)) => s += &format!(" DEFAULT {e}"),
        _ => {}
    }
    if c.not_null {
        s += &format!(" {}NOT NULL{}", not_null_name(c), if c.no_inherit { " NO INHERIT" } else { "" });
    }
    s
}

/// The column as a parent gives it: the rest a table can only say apart ([`column_changes`]).
fn same_column(a: &ColumnRow, b: &ColumnRow) -> bool {
    a.data_type == b.data_type && a.collation == b.collation && a.identity == b.identity && a.generated == b.generated && (a.generated.is_empty() || a.default == b.default)
}

/// What a table says of a column that it does not define, because it comes from a parent or from a type.
fn column_changes(cat: &Catalog, r: &Relation) -> Vec<String> {
    let of_type = r.options.of_type.is_some();
    let parents: Vec<&QName> = r.partition_of.iter().map(|(p, _)| p).chain(&r.options.inherits).collect();
    let parents: Vec<&Relation> = parents.iter().filter_map(|p| cat.relations.iter().find(|x| &x.name == *p)).collect();
    let mut out = vec![];
    for c in &r.columns {
        let up = parents.iter().flat_map(|p| &p.columns).find(|x| x.name == c.name);
        if !of_type && (up.is_none() || (r.partition_of.is_none() && !(c.inherited && up.is_some_and(|u| same_column(u, c))))) {
            continue;
        }
        if r.partition_of.is_none() && !of_type {
            if c.default != up.and_then(|u| u.default.clone()) {
                out.push(format!("ALTER COLUMN {} SET DEFAULT {}", quote_ident(&c.name), c.default.as_deref().unwrap_or("NULL")));
            }
            if c.not_null && !up.is_some_and(|u| u.not_null) {
                out.push(format!("ALTER COLUMN {} SET NOT NULL", quote_ident(&c.name)));
            }
        }
        for (what, own, theirs) in [("STORAGE", &c.storage, up.and_then(|u| u.storage.as_ref())), ("COMPRESSION", &c.compression, up.and_then(|u| u.compression.as_ref()))] {
            if own.as_ref() != theirs {
                let usual = if cat.old_storage && what == "STORAGE" { c.usual_storage.as_str() } else { "DEFAULT" };
                out.push(format!("ALTER COLUMN {} SET {what} {}", quote_ident(&c.name), own.as_deref().unwrap_or(usual)));
            }
        }
    }
    out
}

/// The columns as the table defines them: not those it only inherits, and those of its type only if they say more.
fn column_defs(cat: &Catalog, r: &Relation) -> Vec<String> {
    let parents: Vec<&Relation> = r.options.inherits.iter().filter_map(|p| cat.relations.iter().find(|x| &x.name == p)).collect();
    let from_parent = |c: &ColumnRow| {
        let mut same = parents.iter().flat_map(|p| &p.columns).filter(|x| x.name == c.name).peekable();
        c.inherited && (same.peek().is_none() || same.any(|d| same_column(d, c)))
    };
    let own = r.columns.iter().filter(|c| !from_parent(c));
    if r.options.of_type.is_none() {
        return own.map(column_def).collect();
    }
    own.map(|c| (c, column_rest(c))).filter(|(_, rest)| !rest.is_empty()).map(|(c, rest)| format!("{} WITH OPTIONS{rest}", quote_ident(&c.name))).collect()
}

/// What a partition says of its columns: a default or a `NOT NULL` that its parent does not have.
fn partition_columns(cat: &Catalog, r: &Relation) -> String {
    let parent = r.partition_of.as_ref().and_then(|(p, _)| cat.relations.iter().find(|x| &x.name == p));
    let own = |c: &ColumnRow| {
        let up = parent?.columns.iter().find(|x| x.name == c.name)?;
        let mut s = String::new();
        if c.default != up.default && c.generated.is_empty() {
            s += &format!(" DEFAULT {}", c.default.as_deref().unwrap_or("NULL"));
        }
        if c.not_null && !up.not_null {
            s += " NOT NULL";
        }
        (!s.is_empty()).then(|| format!("{}{s}", quote_ident(&c.name)))
    };
    let own: Vec<String> = r.columns.iter().filter_map(own).collect();
    if own.is_empty() { String::new() } else { format!(" ({})", own.join(", ")) }
}

impl ConstraintRow {
    /// Whether the model has no place for this foreign key: it stays in the text of its table.
    fn only_text(&self) -> bool {
        self.kind == 'f' && parse_file(&format!("ALTER TABLE t ADD CONSTRAINT c {}", self.def)).is_ok_and(|(s, _)| s.iter().any(|s| matches!(s.item, Item::Opaque { .. })))
    }

    fn definition(&self) -> String {
        // The storage goes after the last list of columns, before `DEFERRABLE` and the `WHERE` of an `EXCLUDE`.
        let list = if self.kind == 'x' { self.def.find(" WHERE (").unwrap_or(self.def.len()) } else { self.def.len() };
        match (&self.storage, self.def[..list].rfind(')')) {
            (Some(s), Some(at)) => format!("{}{s}{}", &self.def[..=at], &self.def[at + 1..]),
            _ => self.def.clone(),
        }
    }
}

/// `name=value` as SQL.
fn storage_option(o: &str) -> String {
    let (name, value) = o.split_once('=').unwrap_or((o, "true"));
    let plain = !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_')) && (value.parse::<f64>().is_ok() || matches!(value, "true" | "false" | "on" | "off" | "auto"));
    format!("{name}={}", if plain { value.to_string() } else { literal(value) })
}

impl Relation {
    /// The options the model does not have, as the user reads them.
    fn options(&self) -> Vec<String> {
        let o = &self.options;
        let mut out: Vec<String> = o.of_type.iter().map(|t| format!("OF {t}")).collect();
        if !o.inherits.is_empty() {
            out.push(format!("INHERITS ({})", o.inherits.iter().map(quote_qname).collect::<Vec<_>>().join(", ")));
        }
        out.extend(o.access_method.iter().map(|m| format!("USING {}", quote_ident(m))));
        out.extend(o.with.iter().map(|w| storage_option(w)));
        out.extend(o.tablespace.iter().map(|t| format!("TABLESPACE {}", quote_ident(t))));
        for c in &self.columns {
            let own = c.sequence.iter().cloned().chain(c.storage.iter().map(|s| format!("STORAGE {s}"))).chain(c.compression.iter().map(|m| format!("COMPRESSION {m}")));
            out.extend(own.chain(c.no_inherit.then(|| "NOT NULL NO INHERIT".to_string())).map(|x| format!("{} {x}", quote_ident(&c.name))));
        }
        out.extend(self.constraints.iter().filter_map(|k| k.storage.as_ref().map(|s| format!("{}{s}", quote_ident(&k.name)))));
        out.extend(self.constraints.iter().filter(|k| k.only_text()).map(|k| format!("{} {}", quote_ident(&k.name), k.def)));
        out
    }

    fn without_options(&self) -> Relation {
        let mut r = Relation { options: TableOptions::default(), ..self.clone() };
        for c in &mut r.columns {
            (c.sequence, c.storage, c.compression, c.inherited, c.no_inherit) = (None, None, None, false, false);
        }
        r.constraints.retain(|k| !k.only_text());
        r.constraints.iter_mut().for_each(|k| (k.inherited, k.storage) = (false, None));
        r
    }
}

/// One `(label, statement)` per object part: the label names the object for warnings.
pub fn statements(cat: &Catalog) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut add = |label: &str, sql: String| out.push((label.to_string(), sql));
    for s in &cat.schemas {
        add(&s.name, format!("CREATE SCHEMA {};", quote_ident(&s.name)));
        if let Some(c) = &s.comment {
            add(&s.name, format!("COMMENT ON SCHEMA {} IS {};", quote_ident(&s.name), literal(c)));
        }
    }
    for (name, schema) in &cat.extensions {
        let with = if schema == "public" { String::new() } else { format!(" WITH SCHEMA {}", quote_ident(schema)) };
        add(name, format!("CREATE EXTENSION IF NOT EXISTS {}{with};", quote_ident(name)));
    }
    for t in &cat.types {
        let q = quote_qname(&t.name);
        let sql = match &t.kind {
            TypeKind::Enum(labels) => format!("CREATE TYPE {q} AS ENUM ({});", labels.iter().map(|l| literal(l)).collect::<Vec<_>>().join(", ")),
            TypeKind::Domain { base, collation: co, default, not_null, checks } => {
                let mut s = format!("CREATE DOMAIN {q} AS {base}");
                if let Some(co) = co {
                    s += &format!(" COLLATE {}", collation(co));
                }
                if let Some(d) = default {
                    s += &format!(" DEFAULT {d}");
                }
                if *not_null {
                    s += " NOT NULL";
                }
                for (n, def) in checks.iter().filter(|(_, def)| !def.ends_with(" NOT VALID")) {
                    s += &format!(" CONSTRAINT {} {def}", quote_ident(n));
                }
                s + ";"
            }
            TypeKind::Composite(attrs) => format!("CREATE TYPE {q} AS ({});", attrs.iter().map(|(n, t, co)| format!("{} {t}{}", quote_ident(n), co.as_ref().map(|c| format!(" COLLATE {}", collation(c))).unwrap_or_default())).collect::<Vec<_>>().join(", ")),
            TypeKind::Range { subtype, multirange } => format!("CREATE TYPE {q} AS RANGE (SUBTYPE = {subtype}{});", multirange.as_ref().map(|m| format!(", MULTIRANGE_TYPE_NAME = {}", quote_qname(&QName::new(&t.name.schema, m)))).unwrap_or_default()),
        };
        add(&t.name.to_string(), sql);
        if let TypeKind::Domain { checks, .. } = &t.kind {
            for (n, def) in checks.iter().filter(|(_, def)| def.ends_with(" NOT VALID")) {
                add(&t.name.to_string(), format!("ALTER DOMAIN {q} ADD CONSTRAINT {} {def};", quote_ident(n)));
            }
        }
    }
    for s in &cat.sequences {
        let q = quote_qname(&s.name);
        let [start, inc, min, max, cache] = &s.numbers;
        let cycle = if s.cycle { " CYCLE" } else { "" };
        add(&s.name.to_string(), format!("CREATE {}SEQUENCE {q} AS {} INCREMENT BY {inc} MINVALUE {min} MAXVALUE {max} START WITH {start} CACHE {cache}{cycle};", if s.unlogged { "UNLOGGED " } else { "" }, s.data_type));
        if let Some((t, c)) = &s.owned_by {
            add(&s.name.to_string(), format!("ALTER SEQUENCE {q} OWNED BY {}.{};", quote_qname(t), quote_ident(c)));
        }
        add(&s.name.to_string(), format!("ALTER SEQUENCE {q} OWNER TO {};", quote_ident(&s.owner)));
    }
    for r in &cat.relations {
        let (q, label) = (quote_qname(&r.name), r.name.to_string());
        let child = r.partition_of.is_some();
        // In `CREATE TABLE` a `NOT VALID` constraint is valid. With `NO INHERIT` the model does not have it: only there it keeps the table as text.
        let as_text = child || r.unlogged || r.partition_by.is_some() || !r.options().is_empty();
        let later = |k: &ConstraintRow| k.kind == 'c' && k.def.ends_with(" NOT VALID") && (as_text || !k.def.ends_with(" NO INHERIT NOT VALID"));
        let mut r = std::borrow::Cow::Borrowed(r);
        if r.columns.iter().any(|c| c.not_valid) {
            r.to_mut().columns.iter_mut().for_each(|c| c.not_null &= !c.not_valid);
        }
        let r = r.as_ref();
        let (create, what) = match &r.view {
            Some(v) => {
                let mat = if v.materialized { "MATERIALIZED " } else { "" };
                let with = v.options.as_ref().map(|o| format!(" WITH ({o})")).unwrap_or_default();
                let method = r.options.access_method.as_ref().map(|m| format!(" USING {}", quote_ident(m))).unwrap_or_default();
                let tablespace = r.options.tablespace.as_ref().map(|t| format!(" TABLESPACE {}", quote_ident(t))).unwrap_or_default();
                (format!("CREATE {mat}VIEW {q}{method}{with}{tablespace} AS {};", v.query.trim().trim_end_matches(';').trim_end()), format!("{mat}VIEW"))
            }
            None => {
                let mut s = format!("CREATE {}TABLE {q}", if r.unlogged { "UNLOGGED " } else { "" });
                let (o, inline) = (&r.options, |k: &ConstraintRow| !child && !k.inherited && !later(k) && (k.kind != 'f' || k.only_text()));
                let elems: Vec<String> = if child { vec![] } else { column_defs(cat, r) }
                    .into_iter()
                    .chain(r.constraints.iter().filter(|k| inline(k)).map(|k| format!("CONSTRAINT {} {}", quote_ident(&k.name), k.definition())))
                    .collect();
                match &r.partition_of {
                    Some((p, bound)) => s += &format!(" PARTITION OF {}{} {bound}", quote_qname(p), partition_columns(cat, r)),
                    None if o.of_type.is_some() => {
                        s += &format!(" OF {}", o.of_type.as_deref().unwrap_or_default());
                        if !elems.is_empty() {
                            s += &format!(" (\n  {}\n)", elems.join(",\n  "));
                        }
                    }
                    None if elems.is_empty() => s += " ()",
                    None => s += &format!(" (\n  {}\n)", elems.join(",\n  ")),
                }
                if !o.inherits.is_empty() {
                    s += &format!(" INHERITS ({})", o.inherits.iter().map(quote_qname).collect::<Vec<_>>().join(", "));
                }
                if let Some(by) = &r.partition_by {
                    s += &format!(" PARTITION BY {by}");
                }
                if let Some(m) = &o.access_method {
                    s += &format!(" USING {}", quote_ident(m));
                }
                if !o.with.is_empty() {
                    s += &format!(" WITH ({})", o.with.iter().map(|w| storage_option(w)).collect::<Vec<_>>().join(", "));
                }
                if let Some(t) = &o.tablespace {
                    s += &format!(" TABLESPACE {}", quote_ident(t));
                }
                (s + ";", "TABLE".to_string())
            }
        };
        add(&label, create);
        if r.view.is_some() {
            for (c, d) in r.columns.iter().filter_map(|c| c.default.as_ref().map(|d| (c, d))) {
                add(&label, format!("ALTER VIEW {q} ALTER COLUMN {} SET DEFAULT {d};", quote_ident(&c.name)));
            }
        } else {
            for change in column_changes(cat, r) {
                add(&label, format!("ALTER TABLE {q} {change};"));
            }
        }
        for c in r.columns.iter().filter(|c| c.not_valid) {
            add(&label, format!("ALTER TABLE {q} ADD {}NOT NULL {} NOT VALID;", not_null_name(c), quote_ident(&c.name)));
        }
        for k in r.constraints.iter().filter(|k| (child || later(k) || (k.kind == 'f' && !k.only_text())) && !k.inherited) {
            add(&label, format!("ALTER TABLE {q} ADD CONSTRAINT {} {};", quote_ident(&k.name), k.definition()));
        }
        for i in r.indexes.iter().chain(r.named_pieces.iter().filter(|_| child)) {
            add(&label, format!("{i};"));
        }
        for t in &r.triggers {
            add(&label, format!("{t};"));
        }
        for (_, word) in [(r.row_security.0, "ENABLE"), (r.row_security.1, "FORCE")].into_iter().filter(|(on, _)| *on) {
            add(&label, format!("ALTER TABLE {q} {word} ROW LEVEL SECURITY;"));
        }
        for p in &r.policies {
            add(&label, format!("{p};"));
        }
        if let Some(c) = &r.comment {
            add(&label, format!("COMMENT ON {what} {q} IS {};", literal(c)));
        }
        for c in r.columns.iter().filter(|c| c.comment.is_some()) {
            add(&label, format!("COMMENT ON COLUMN {q}.{} IS {};", quote_ident(&c.name), literal(c.comment.as_deref().unwrap_or_default())));
        }
        // `ALTER TABLE` also works on views: it is what the reader keeps next to the view.
        add(&label, format!("ALTER TABLE {q} OWNER TO {};", quote_ident(&r.owner)));
        for g in &r.grants {
            let to = g.role.as_deref().map(quote_ident).unwrap_or_else(|| "PUBLIC".into());
            add(&label, format!("GRANT {} ON TABLE {q} TO {to};", g.privileges.join(", ")));
        }
    }
    for (name, def) in &cat.functions {
        add(&name.to_string(), format!("{};", def.trim().trim_end_matches(';').trim_end()));
    }
    for (name, sql) in &cat.comments {
        add(&name.to_string(), sql.clone());
    }
    out
}

/// The catalog as one SQL script (statements separated by a blank line).
pub fn render(cat: &Catalog) -> String {
    statements(cat).into_iter().map(|(_, s)| s).collect::<Vec<_>>().join("\n\n")
}

// Fixed fragments (no user input): everything but the system schemas and extension members.
const NS: &str = r"n.nspname NOT LIKE 'pg\_%' AND n.nspname <> 'information_schema'";

/// `NS`, narrowed to the schemas picked for this compare (quoted here: they come from the user's click).
fn ns_clause(ds: &Datasource) -> String {
    if ds.scope.is_empty() {
        return NS.to_string();
    }
    let list: Vec<String> = ds.scope.iter().map(|n| format!("'{}'", n.replace('\'', "''"))).collect();
    format!("{NS} AND n.nspname IN ({})", list.join(", "))
}

fn not_ext(class: &str, oid: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = '{class}'::regclass AND d.objid = {oid} AND d.deptype = 'e')")
}

async fn rows(tx: &Transaction<'_>, sql: &str) -> Result<Vec<Row>, String> {
    tx.query(sql, &[]).await.map_err(|e| error_text(&e))
}

fn qn(r: &Row, i: usize) -> QName {
    QName::new(r.get::<_, String>(i), r.get::<_, String>(i + 1))
}

/// The indexes that have a place of their own in the model: not those of a constraint, of a partition that has them
/// from its parent, or of a materialized view.
const OWN_INDEX: &str = "NOT ic.relispartition AND t.relkind <> 'm' AND NOT EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.contype IN ('p', 'u', 'x'))";

/// What says that a trigger, or a rule, does not run as the others do.
fn state_of(table: &QName, enabled: &str, kind: &str, name: &str) -> Option<String> {
    let words = match enabled {
        "D" => "DISABLE",
        "R" => "ENABLE REPLICA",
        "A" => "ENABLE ALWAYS",
        _ => return None,
    };
    Some(format!("ALTER TABLE {} {words} {kind} {}", quote_qname(table), quote_ident(name)))
}

/// What is in the database and is not in the model: how many of each kind, in the words of SQL.
async fn not_read(tx: &Transaction<'_>, ds: &Datasource, grants: bool) -> Result<Vec<String>, String> {
    let ns = ns_clause(ds);
    let of_relation = |label: &str, from: &str, relation: &str, cond: &str| {
        format!("SELECT '{label}', count(*) FROM {from} JOIN pg_class c ON c.oid = {relation} JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {ns} AND {cond} AND {}", not_ext("pg_class", "c.oid"))
    };
    let of_schema = |label: &str, class: &str, schema: &str, cond: &str| format!("SELECT '{label}', count(*) FROM {class} x JOIN pg_namespace n ON n.oid = x.{schema} WHERE {ns} AND {cond} AND {}", not_ext(class, "x.oid"));
    let commented = |label: &str, class: &str| format!("EXISTS (SELECT 1 FROM pg_description d WHERE d.classoid = '{class}'::regclass AND d.objoid = {label}.oid AND d.objsubid = 0)");
    let mut all = vec![
        // The one that a partition has from its parent, when it says something else.
        of_relation("DISABLE TRIGGER", "pg_trigger x", "x.tgrelid", "NOT x.tgisinternal AND x.tgenabled <> (SELECT p.tgenabled FROM pg_trigger p WHERE p.oid = x.tgparentid)"),
        of_relation("FOREIGN TABLE", "pg_foreign_table x", "x.ftrelid", "true"),
        of_schema("COLLATION", "pg_collation", "collnamespace", "true"),
        of_schema("OPERATOR", "pg_operator", "oprnamespace", "true"),
        of_schema("TEXT SEARCH CONFIGURATION", "pg_ts_config", "cfgnamespace", "true"),
        of_schema("TEXT SEARCH DICTIONARY", "pg_ts_dict", "dictnamespace", "true"),
        of_relation("COMMENT ON INDEX", "(SELECT 1) x", "c.oid", &format!("c.relkind IN ('i', 'I') AND NOT EXISTS (SELECT 1 FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid JOIN pg_class t ON t.oid = i.indrelid WHERE i.indexrelid = c.oid AND {}) AND {}", OWN_INDEX, commented("c", "pg_class"))),
        of_relation("COMMENT ON SEQUENCE", "(SELECT 1) x", "c.oid", &format!("c.relkind = 'S' AND EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'i') AND {}", commented("c", "pg_class"))),
        of_relation("COMMENT ON CONSTRAINT", "pg_constraint x", "x.conrelid", &format!("NOT (x.contype IN ('p', 'u', 'c', 'x', 'f') AND x.conparentid = 0 AND x.conislocal) AND {}", commented("x", "pg_constraint"))),
        of_relation("COMMENT ON TRIGGER", "pg_trigger x", "x.tgrelid", &format!("x.tgparentid <> 0 AND {}", commented("x", "pg_trigger"))),
    ];
    if grants {
        all.extend([
            of_relation("GRANT ON COLUMN", "pg_attribute x", "x.attrelid", "x.attacl IS NOT NULL AND NOT x.attisdropped"),
            of_relation("WITH GRANT OPTION", "(SELECT 1) x", "c.oid", "c.relkind IN ('r', 'p', 'v', 'm') AND EXISTS (SELECT 1 FROM aclexplode(c.relacl) a WHERE a.is_grantable AND a.grantee <> c.relowner)"),
            of_relation("GRANT ON SEQUENCE", "(SELECT 1) x", "c.oid", "c.relkind = 'S' AND c.relacl IS NOT NULL"),
            of_schema("GRANT ON FUNCTION", "pg_proc", "pronamespace", "x.proacl IS NOT NULL"),
            of_schema("GRANT ON TYPE", "pg_type", "typnamespace", "x.typacl IS NOT NULL"),
            // `public` always has some.
            of_schema("GRANT ON SCHEMA", "pg_namespace", "oid", "x.nspacl IS NOT NULL AND n.nspname <> 'public'"),
        ]);
    }
    // Those of the whole database, when a compare is not only about some schemas.
    if ds.scope.is_empty() {
        let of_database = |label: &str, class: &str, cond: &str| format!("SELECT '{label}', count(*) FROM {class} x WHERE {cond} AND {}", not_ext(class, "x.oid"));
        // Below 16384 are the ones of PostgreSQL.
        all.extend([of_database("CAST", "pg_cast", "x.oid >= 16384 AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_cast'::regclass AND d.objid = x.oid AND d.deptype = 'i')"), of_database("EVENT TRIGGER", "pg_event_trigger", "true"), of_database("PUBLICATION", "pg_publication", "true"), of_database("SERVER", "pg_foreign_server", "true")]);
    }
    Ok(rows(tx, &all.join(" UNION ALL ")).await?.iter().map(|r| (r.get::<_, &str>(0), r.get::<_, i64>(1))).filter(|(_, n)| *n > 0).map(|(kind, n)| format!("{kind} ({n})")).collect())
}

async fn read_catalog(tx: &Transaction<'_>, ds: &Datasource, grants: bool, warnings: &mut Vec<String>) -> Result<Catalog, String> {
    let old = rows(tx, "SELECT current_setting('server_version_num')::int < 160000").await?;
    let mut cat = Catalog { old_storage: old.first().is_some_and(|r| r.get(0)), ..Default::default() };
    let ns = ns_clause(ds);

    for r in rows(tx, &format!("SELECT n.nspname::text, obj_description(n.oid, 'pg_namespace') FROM pg_namespace n WHERE {ns} AND n.nspname <> 'public' AND {} ORDER BY 1", not_ext("pg_namespace", "n.oid"))).await? {
        cat.schemas.push(SchemaRow { name: r.get(0), comment: r.get(1) });
    }
    for r in rows(tx, "SELECT e.extname::text, n.nspname::text FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname <> 'plpgsql' ORDER BY 1").await? {
        cat.extensions.push((r.get(0), r.get(1)));
    }

    // Types.
    let mut push_type = |name: QName, kind: TypeKind| {
        if included(ds, &name) {
            cat.types.push(TypeRow { name, kind });
        }
    };
    let ty = |cols: &str, from: &str, extra: &str| format!("SELECT n.nspname::text, t.typname::text, {cols} FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace {from} WHERE {ns} AND {} {extra} ORDER BY 1, 2", not_ext("pg_type", "t.oid"));
    for r in rows(tx, &ty("(SELECT array_agg(e.enumlabel::text ORDER BY e.enumsortorder) FROM pg_enum e WHERE e.enumtypid = t.oid)", "", "AND t.typtype = 'e'")).await? {
        push_type(qn(&r, 0), TypeKind::Enum(r.get(2)));
    }
    // A domain takes the default of the one it is made of.
    let domains = ty(
        "format_type(t.typbasetype, t.typtypmod), cn.nspname::text, co.collname::text, \
         CASE WHEN b.typtype = 'd' AND pg_get_expr(t.typdefaultbin, 0) IS NOT DISTINCT FROM pg_get_expr(b.typdefaultbin, 0) THEN NULL WHEN b.typtype = 'd' THEN coalesce(pg_get_expr(t.typdefaultbin, 0), 'NULL') ELSE pg_get_expr(t.typdefaultbin, 0) END, t.typnotnull, \
         (SELECT array_agg(k.conname::text ORDER BY k.conname) FROM pg_constraint k WHERE k.contypid = t.oid AND k.contype = 'c'), \
         (SELECT array_agg(pg_get_constraintdef(k.oid) ORDER BY k.conname) FROM pg_constraint k WHERE k.contypid = t.oid AND k.contype = 'c')",
        "JOIN pg_type b ON b.oid = t.typbasetype LEFT JOIN pg_collation co ON co.oid = t.typcollation AND t.typcollation <> b.typcollation LEFT JOIN pg_namespace cn ON cn.oid = co.collnamespace",
        "AND t.typtype = 'd'",
    );
    for r in rows(tx, &domains).await? {
        let (names, defs): (Option<Vec<String>>, Option<Vec<String>>) = (r.get(7), r.get(8));
        let collation = r.get::<_, Option<String>>(3).zip(r.get::<_, Option<String>>(4)).map(|(s, n)| QName::new(s, n));
        let checks = names.unwrap_or_default().into_iter().zip(defs.unwrap_or_default()).collect();
        push_type(qn(&r, 0), TypeKind::Domain { base: r.get(2), collation, default: r.get(5), not_null: r.get(6), checks });
    }
    let composites = ty(
        "(SELECT array_agg(a.attname::text ORDER BY a.attnum) FROM pg_attribute a WHERE a.attrelid = t.typrelid AND a.attnum > 0 AND NOT a.attisdropped), \
         (SELECT array_agg(format_type(a.atttypid, a.atttypmod) ORDER BY a.attnum) FROM pg_attribute a WHERE a.attrelid = t.typrelid AND a.attnum > 0 AND NOT a.attisdropped), \
         (SELECT array_agg(cn.nspname::text ORDER BY a.attnum) FROM pg_attribute a JOIN pg_type at ON at.oid = a.atttypid LEFT JOIN pg_collation co ON co.oid = a.attcollation AND a.attcollation <> at.typcollation LEFT JOIN pg_namespace cn ON cn.oid = co.collnamespace WHERE a.attrelid = t.typrelid AND a.attnum > 0 AND NOT a.attisdropped), \
         (SELECT array_agg(co.collname::text ORDER BY a.attnum) FROM pg_attribute a JOIN pg_type at ON at.oid = a.atttypid LEFT JOIN pg_collation co ON co.oid = a.attcollation AND a.attcollation <> at.typcollation WHERE a.attrelid = t.typrelid AND a.attnum > 0 AND NOT a.attisdropped)",
        "JOIN pg_class c ON c.oid = t.typrelid",
        "AND t.typtype = 'c' AND c.relkind = 'c'",
    );
    for r in rows(tx, &composites).await? {
        let (names, types): (Option<Vec<String>>, Option<Vec<String>>) = (r.get(2), r.get(3));
        type Names = Option<Vec<Option<String>>>;
        let (schemas, collations): (Names, Names) = (r.get(4), r.get(5));
        let collations = schemas.unwrap_or_default().into_iter().zip(collations.unwrap_or_default()).map(|(s, n)| Some(QName::new(s?, n?)));
        push_type(qn(&r, 0), TypeKind::Composite(names.unwrap_or_default().into_iter().zip(types.unwrap_or_default()).zip(collations).map(|((n, t), c)| (n, t, c)).collect()));
    }
    let ranges = ty(
        "format_type(g.rngsubtype, NULL), (g.rngcanonical = 0 AND g.rngsubdiff = 0 AND (g.rngcollation = 0 OR g.rngcollation = st.typcollation) AND EXISTS (SELECT 1 FROM pg_opclass oc WHERE oc.oid = g.rngsubopc AND oc.opcdefault)), \
         CASE WHEN m.typname <> CASE WHEN t.typname LIKE '%range%' THEN regexp_replace(t.typname, 'range', 'multirange') ELSE t.typname || '_multirange' END THEN m.typname::text END",
        // Before 14 there are no multiranges.
        "JOIN pg_range g ON g.rngtypid = t.oid JOIN pg_type st ON st.oid = g.rngsubtype LEFT JOIN pg_type m ON m.oid = (to_jsonb(g) ->> 'rngmultitypid')::oid",
        "AND t.typtype = 'r'",
    );
    for r in rows(tx, &ranges).await? {
        if r.get::<_, bool>(3) {
            push_type(qn(&r, 0), TypeKind::Range { subtype: r.get(2), multirange: r.get(4) });
        } else if included(ds, &qn(&r, 0)) {
            warnings.push(open_schema_core::tr!("Tipo range {}: opzioni non supportate (canonical, subtype_diff, collation o opclass), non letto", "Range type {}: options not supported (canonical, subtype_diff, collation or opclass), not read", qn(&r, 0)));
        }
    }

    // Sequences not owned by an identity column.
    let seqs = format!(
        "SELECT n.nspname::text, c.relname::text, format_type(s.seqtypid, NULL), s.seqstart::text, s.seqincrement::text, s.seqmin::text, s.seqmax::text, s.seqcache::text, s.seqcycle, \
         (SELECT array[tn.nspname::text, tc.relname::text, a.attname::text] FROM pg_depend d JOIN pg_class tc ON tc.oid = d.refobjid JOIN pg_namespace tn ON tn.oid = tc.relnamespace \
          JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid \
          WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.refclassid = 'pg_class'::regclass AND d.deptype = 'a'), c.relpersistence = 'u', pg_get_userbyid(c.relowner)::text \
         FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE {ns} AND {} AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'i') ORDER BY 1, 2",
        not_ext("pg_class", "c.oid")
    );
    for r in rows(tx, &seqs).await? {
        let name = qn(&r, 0);
        if included(ds, &name) {
            let owned_by = r.get::<_, Option<Vec<String>>>(9).map(|o| (QName::new(&o[0], &o[1]), o[2].clone()));
            cat.sequences.push(SequenceRow { name, data_type: r.get(2), numbers: [r.get(3), r.get(4), r.get(5), r.get(6), r.get(7)], cycle: r.get(8), unlogged: r.get(10), owner: r.get(11), owned_by });
        }
    }

    // Tables and views, then what hangs on them (by oid).
    let rels = format!(
        "SELECT c.oid, n.nspname::text, c.relname::text, c.relkind::text, c.relpersistence::text, pg_get_userbyid(c.relowner)::text, obj_description(c.oid, 'pg_class'), \
         CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END, \
         CASE WHEN c.relispartition THEN pg_get_expr(c.relpartbound, c.oid) END, \
         (SELECT pn.nspname::text FROM pg_inherits i JOIN pg_class pc ON pc.oid = i.inhparent JOIN pg_namespace pn ON pn.oid = pc.relnamespace WHERE i.inhrelid = c.oid AND c.relispartition), \
         (SELECT pc.relname::text FROM pg_inherits i JOIN pg_class pc ON pc.oid = i.inhparent WHERE i.inhrelid = c.oid AND c.relispartition), \
         CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END, \
         CASE WHEN c.relkind IN ('v', 'm') THEN array_to_string(c.reloptions, ', ') END, \
         CASE WHEN c.reloftype <> 0 THEN format_type(c.reloftype, NULL) END, \
         CASE WHEN c.relkind IN ('r', 'p', 'm') THEN (SELECT am.amname::text FROM pg_am am WHERE am.oid = c.relam AND am.amname <> 'heap') END, \
         CASE WHEN c.relkind IN ('r', 'p') THEN coalesce(c.reloptions, '{{}}') || ARRAY(SELECT 'toast.' || o FROM pg_class tc, unnest(tc.reloptions) o WHERE tc.oid = c.reltoastrelid) ELSE '{{}}' END, \
         CASE WHEN c.relkind IN ('r', 'p', 'm') THEN (SELECT ts.spcname::text FROM pg_tablespace ts WHERE ts.oid = c.reltablespace) END \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r', 'p', 'v', 'm') AND {ns} AND {} ORDER BY 2, 3",
        not_ext("pg_class", "c.oid")
    );
    let mut idx: HashMap<u32, usize> = HashMap::new();
    for r in rows(tx, &rels).await? {
        let name = qn(&r, 1);
        if !included(ds, &name) {
            continue;
        }
        let kind: String = r.get(3);
        let partition_of = match (r.get::<_, Option<String>>(8), r.get::<_, Option<String>>(9), r.get::<_, Option<String>>(10)) {
            (Some(bound), Some(s), Some(n)) => Some((QName::new(s, n), bound)),
            _ => None,
        };
        let view = r.get::<_, Option<String>>(11).map(|query| View { materialized: kind == "m", options: r.get::<_, Option<String>>(12).filter(|o| !o.is_empty()), query });
        idx.insert(r.get(0), cat.relations.len());
        cat.relations.push(Relation {
            name,
            unlogged: r.get::<_, String>(4) == "u",
            owner: r.get(5),
            comment: r.get(6),
            partition_by: r.get(7),
            partition_of,
            view,
            columns: vec![],
            constraints: vec![],
            indexes: vec![],
            from_parent: vec![],
            named_pieces: vec![],
            triggers: vec![],
            grants: vec![],
            policies: vec![],
            row_security: (false, false),
            options: TableOptions { of_type: r.get(13), inherits: vec![], access_method: r.get(14), with: r.get(15), tablespace: r.get(16) },
        });
    }
    let parents = "SELECT i.inhrelid, pn.nspname::text, pc.relname::text FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid JOIN pg_class pc ON pc.oid = i.inhparent \
        JOIN pg_namespace pn ON pn.oid = pc.relnamespace WHERE c.relkind IN ('r', 'p') AND NOT c.relispartition ORDER BY i.inhrelid, i.inhseqno";
    for r in rows(tx, parents).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            cat.relations[i].options.inherits.push(qn(&r, 1));
        }
    }
    let columns = format!(
        "SELECT a.attrelid, a.attname::text, format_type(a.atttypid, a.atttypmod), a.attnotnull, a.attidentity::text, a.attgenerated::text, pg_get_expr(d.adbin, d.adrelid), cn.nspname::text, co.collname::text, col_description(a.attrelid, a.attnum), \
         CASE WHEN a.attidentity <> '' THEN (SELECT nullif(concat_ws(' ', \
           CASE WHEN sc.relname !~ '_seq[0-9]*$' THEN format('SEQUENCE NAME %I.%I', sn.nspname, sc.relname) END, \
           CASE WHEN s.seqstart <> CASE WHEN s.seqincrement > 0 THEN s.seqmin ELSE s.seqmax END THEN 'START WITH ' || s.seqstart END, \
           CASE WHEN s.seqincrement <> 1 THEN 'INCREMENT BY ' || s.seqincrement END, \
           CASE WHEN s.seqmin <> CASE WHEN s.seqincrement > 0 THEN 1 ELSE -m.top - 1 END THEN 'MINVALUE ' || s.seqmin END, \
           CASE WHEN s.seqmax <> CASE WHEN s.seqincrement > 0 THEN m.top ELSE -1 END THEN 'MAXVALUE ' || s.seqmax END, \
           CASE WHEN s.seqcache <> 1 THEN 'CACHE ' || s.seqcache END, CASE WHEN s.seqcycle THEN 'CYCLE' END), '') \
           FROM pg_depend sd JOIN pg_sequence s ON s.seqrelid = sd.objid JOIN pg_class sc ON sc.oid = s.seqrelid JOIN pg_namespace sn ON sn.oid = sc.relnamespace, \
           LATERAL (SELECT CASE s.seqtypid WHEN 'int2'::regtype THEN 32767 WHEN 'int4'::regtype THEN 2147483647 ELSE 9223372036854775807 END AS top) m \
           WHERE sd.classid = 'pg_class'::regclass AND sd.refclassid = 'pg_class'::regclass AND sd.refobjid = a.attrelid AND sd.refobjsubid = a.attnum AND sd.deptype = 'i') END, \
         CASE WHEN c.relkind IN ('r', 'p') AND a.attstorage <> t.typstorage THEN CASE a.attstorage WHEN 'p' THEN 'PLAIN' WHEN 'e' THEN 'EXTERNAL' WHEN 'm' THEN 'MAIN' WHEN 'x' THEN 'EXTENDED' END END, \
         CASE to_jsonb(a) ->> 'attcompression' WHEN 'p' THEN 'pglz' WHEN 'l' THEN 'lz4' END, \
         a.attinhcount > 0 AND NOT a.attislocal AND NOT c.relispartition, coalesce(nn.connoinherit, false), NOT coalesce(nn.convalidated, true), \
         CASE t.typstorage WHEN 'p' THEN 'PLAIN' WHEN 'e' THEN 'EXTERNAL' WHEN 'm' THEN 'MAIN' ELSE 'EXTENDED' END, CASE WHEN nn.conislocal THEN nn.conname::text END \
         FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_type t ON t.oid = a.atttypid \
         LEFT JOIN pg_constraint nn ON nn.conrelid = a.attrelid AND nn.contype = 'n' AND nn.conkey[1] = a.attnum \
         LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         LEFT JOIN pg_collation co ON co.oid = a.attcollation AND a.attcollation <> 0 AND a.attcollation <> t.typcollation LEFT JOIN pg_namespace cn ON cn.oid = co.collnamespace \
         WHERE a.attnum > 0 AND NOT a.attisdropped AND c.relkind IN ('r', 'p', 'v', 'm') AND {ns} ORDER BY a.attrelid, a.attnum"
    );
    for r in rows(tx, &columns).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            let usual = object_name(&cat.relations[i].name.name, r.get(1), "not_null");
            let not_null_name = r.get::<_, Option<String>>(17).filter(|n| *n != usual);
            let collation = r.get::<_, Option<String>>(7).zip(r.get::<_, Option<String>>(8)).map(|(s, n)| QName::new(s, n));
            cat.relations[i].columns.push(ColumnRow { name: r.get(1), data_type: r.get(2), not_null: r.get(3), identity: r.get(4), generated: r.get(5), default: r.get(6), collation, comment: r.get(9), sequence: r.get(10), storage: r.get(11), usual_storage: r.get(16), compression: r.get(12), inherited: r.get(13), no_inherit: r.get(14), not_valid: r.get(15), not_null_name });
        }
    }
    // Inherited constraints, indexes and triggers of partitions come from the parent.
    for r in rows(tx, "SELECT k.conrelid, k.conname::text, k.contype::text, pg_get_constraintdef(k.oid), k.coninhcount > 0 AND NOT k.conislocal, \
        CASE WHEN k.contype IN ('p', 'u') THEN ic.reloptions END, CASE WHEN k.contype IN ('p', 'u', 'x') THEN ts.spcname::text END \
        FROM pg_constraint k LEFT JOIN pg_class ic ON ic.oid = k.conindid LEFT JOIN pg_tablespace ts ON ts.oid = ic.reltablespace WHERE k.conrelid <> 0 AND k.contype IN ('p', 'u', 'c', 'x', 'f') AND k.conparentid = 0 ORDER BY k.conrelid, k.conname").await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            let with = r.get::<_, Option<Vec<String>>>(5).map(|o| format!(" WITH ({})", o.iter().map(|w| storage_option(w)).collect::<Vec<_>>().join(", ")));
            let tablespace = r.get::<_, Option<String>>(6).map(|t| format!(" USING INDEX TABLESPACE {}", quote_ident(&t)));
            let storage = with.into_iter().chain(tablespace).reduce(|a, b| a + &b);
            cat.relations[i].constraints.push(ConstraintRow { name: r.get(1), kind: r.get::<_, String>(2).chars().next().unwrap_or('c'), def: r.get(3), inherited: r.get(4), storage });
        }
    }
    // A partitioned index prints `ON ONLY`: without it, creating the index also creates the partitions' ones.
    // Not valid, it is one that some partitions do not have, and `ONLY` stays.
    let indexes = r#"SELECT i.indrelid, regexp_replace(pg_get_indexdef(i.indexrelid), '^(CREATE (UNIQUE )?INDEX ("([^"]|"")*"|[^ ]+) ON )ONLY ', CASE WHEN i.indisvalid THEN '\1' ELSE '\1ONLY ' END), ts.spcname::text, pg_get_expr(i.indpred, i.indrelid)
        FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid LEFT JOIN pg_tablespace ts ON ts.oid = ic.reltablespace
        WHERE NOT ic.relispartition AND (i.indisvalid OR ic.relkind = 'I') AND NOT EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.contype IN ('p', 'u', 'x'))
        ORDER BY i.indrelid, ic.relname"#;
    for r in rows(tx, indexes).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            // The definition does not say the tablespace, which goes before the `WHERE`.
            let (mut def, place, only): (String, Option<String>, Option<String>) = (r.get(1), r.get(2), r.get(3));
            if let Some(place) = place {
                let at = only.map(|p| format!(" WHERE {p}")).filter(|w| def.ends_with(w)).map_or(def.len(), |w| def.len() - w.len());
                def.insert_str(at, &format!(" TABLESPACE {}", quote_ident(&place)));
            }
            cat.relations[i].indexes.push(def);
        }
    }
    // What a partition has because its parent has it. A foreign key to a partitioned table has one for each of its partitions, on the same table.
    let from_parent = "SELECT k.conrelid, k.conname::text, format('ALTER TABLE %s ADD CONSTRAINT %I %s', k.conrelid::regclass, k.conname, pg_get_constraintdef(k.oid)), NULL::text \
        FROM pg_constraint k JOIN pg_constraint up ON up.oid = k.conparentid AND up.conrelid <> k.conrelid WHERE k.contype IN ('p', 'u', 'x', 'f') \
        UNION ALL SELECT i.indrelid, ic.relname::text, regexp_replace(pg_get_indexdef(i.indexrelid), '^(CREATE (UNIQUE )?INDEX (\"([^\"]|\"\")*\"|[^ ]+) ON )ONLY ', CASE WHEN i.indisvalid THEN '\\1' ELSE '\\1ONLY ' END), \
        (SELECT string_agg(a.attname, '_' ORDER BY a.attnum) FROM pg_attribute a WHERE a.attrelid = i.indexrelid) FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid \
        WHERE ic.relispartition AND NOT EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.contype IN ('p', 'u', 'x')) ORDER BY 1, 2";
    for r in rows(tx, from_parent).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            let (r, (name, def, columns)) = (&mut cat.relations[i], (r.get::<_, String>(1), r.get::<_, String>(2), r.get::<_, Option<String>>(3)));
            // PostgreSQL adds a number when the name is taken.
            let usual = columns.as_ref().is_none_or(|c| name.strip_prefix(&object_name(&r.name.name, c, "idx")).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())));
            // Next to another like it, which must not take its place.
            let what = |def: &str| def.split_once(" ON ").map(|(_, what)| what.to_string());
            if !usual || (columns.is_some() && r.indexes.iter().any(|i| what(i) == what(&def))) {
                r.named_pieces.push(def.clone());
            }
            r.from_parent.push((name, def));
        }
    }
    for r in rows(tx, "SELECT t.tgrelid, pg_get_triggerdef(t.oid), t.tgenabled::text, t.tgname::text FROM pg_trigger t WHERE NOT t.tgisinternal AND t.tgparentid = 0 ORDER BY t.tgrelid, t.tgname").await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            let state = state_of(&cat.relations[i].name, r.get(2), "TRIGGER", r.get(3));
            cat.relations[i].triggers.push(r.get(1));
            cat.relations[i].triggers.extend(state);
        }
    }
    let policies = "SELECT p.polrelid, format('CREATE POLICY %I ON %I.%I AS %s FOR %s', p.polname, n.nspname, c.relname, CASE WHEN p.polpermissive THEN 'PERMISSIVE' ELSE 'RESTRICTIVE' END, \
        CASE p.polcmd WHEN 'r' THEN 'SELECT' WHEN 'a' THEN 'INSERT' WHEN 'w' THEN 'UPDATE' WHEN 'd' THEN 'DELETE' ELSE 'ALL' END) \
        || CASE WHEN 0 = ANY (p.polroles) THEN '' ELSE ' TO ' || (SELECT string_agg(quote_ident(r.rolname), ', ' ORDER BY r.rolname) FROM pg_roles r WHERE r.oid = ANY (p.polroles)) END \
        || coalesce(' USING (' || pg_get_expr(p.polqual, p.polrelid) || ')', '') || coalesce(' WITH CHECK (' || pg_get_expr(p.polwithcheck, p.polrelid) || ')', '') \
        FROM pg_policy p JOIN pg_class c ON c.oid = p.polrelid JOIN pg_namespace n ON n.oid = c.relnamespace ORDER BY p.polrelid, p.polname";
    for r in rows(tx, "SELECT oid, relrowsecurity, relforcerowsecurity FROM pg_class WHERE relrowsecurity OR relforcerowsecurity").await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            cat.relations[i].row_security = (r.get(1), r.get(2));
        }
    }
    for r in rows(tx, policies).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            cat.relations[i].policies.push(r.get(1));
        }
    }
    let others = "SELECT ev_class, 1, rulename::text, pg_get_ruledef(oid), ev_enabled::text FROM pg_rewrite WHERE rulename <> '_RETURN' \
        UNION ALL SELECT stxrelid, 2, stxnamespace::regnamespace || '.' || stxname, pg_get_statisticsobjdef(oid), 'O' FROM pg_statistic_ext ORDER BY 1, 2, 3";
    for r in rows(tx, others).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            cat.relations[i].policies.push(r.get::<_, String>(3).trim_end_matches(';').to_string());
            let state = state_of(&cat.relations[i].name, r.get(4), "RULE", r.get(2));
            cat.relations[i].policies.extend(state);
        }
    }
    // The comments of what belongs to a table, with it.
    let on = |class: &str, table: &str, word: &str, name: &str| {
        format!("SELECT x.{table} AS relation, format('COMMENT ON {word} %I ON %I.%I IS %L', x.{name}, n.nspname, c.relname, d.description) AS sql \
            FROM {class} x JOIN pg_class c ON c.oid = x.{table} JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_description d ON d.classoid = '{class}'::regclass AND d.objoid = x.oid AND d.objsubid = 0")
    };
    let of_parts = [
        format!("{} WHERE NOT x.tgisinternal AND x.tgparentid = 0", on("pg_trigger", "tgrelid", "TRIGGER", "tgname")),
        format!("{} WHERE x.rulename <> '_RETURN'", on("pg_rewrite", "ev_class", "RULE", "rulename")),
        on("pg_policy", "polrelid", "POLICY", "polname"),
        "SELECT x.stxrelid, format('COMMENT ON STATISTICS %I.%I IS %L', x.stxnamespace::regnamespace::name, x.stxname, d.description) FROM pg_statistic_ext x \
            JOIN pg_description d ON d.classoid = 'pg_statistic_ext'::regclass AND d.objoid = x.oid".to_string(),
        format!("{} WHERE x.contype IN ('p', 'u', 'c', 'x', 'f') AND x.conparentid = 0 AND x.conislocal", on("pg_constraint", "conrelid", "CONSTRAINT", "conname")),
        format!("SELECT i.indrelid, format('COMMENT ON INDEX %I.%I IS %L', n.nspname, ic.relname, d.description) FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid JOIN pg_namespace n ON n.oid = ic.relnamespace \
            JOIN pg_class t ON t.oid = i.indrelid JOIN pg_description d ON d.classoid = 'pg_class'::regclass AND d.objoid = ic.oid AND d.objsubid = 0 WHERE {OWN_INDEX}"),
    ];
    for r in rows(tx, &format!("{} ORDER BY 1, 2", of_parts.join(" UNION ALL "))).await? {
        if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
            cat.relations[i].policies.push(r.get(1));
        }
    }
    if grants {
        let sql = format!(
            "SELECT c.oid, CASE WHEN a.grantee = 0 THEN NULL ELSE pg_get_userbyid(a.grantee)::text END, a.privilege_type::text \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace, aclexplode(c.relacl) a \
             WHERE c.relkind IN ('r', 'p', 'v', 'm') AND {ns} AND a.grantee <> c.relowner ORDER BY c.oid, 2 NULLS FIRST, 3"
        );
        for r in rows(tx, &sql).await? {
            if let Some(&i) = idx.get(&r.get::<_, u32>(0)) {
                let (role, privilege): (Option<String>, String) = (r.get(1), r.get(2));
                match cat.relations[i].grants.last_mut().filter(|g| g.role == role) {
                    Some(g) => g.privileges.push(privilege),
                    None => cat.relations[i].grants.push(GrantRow { role, privileges: vec![privilege] }),
                }
            }
        }
    }

    // Those of a range type come with it.
    let funcs = format!(
        "SELECT n.nspname::text, p.proname::text, p.prokind::text, CASE WHEN p.prokind IN ('f', 'p') THEN pg_get_functiondef(p.oid) END, pg_get_userbyid(p.proowner)::text, \
         ARRAY(SELECT CASE WHEN a.grantee <> 0 THEN pg_get_userbyid(a.grantee)::text END FROM aclexplode(coalesce(p.proacl, acldefault('f', p.proowner))) a ORDER BY a.grantee), \
         ARRAY(SELECT a.is_grantable AND a.grantee <> p.proowner FROM aclexplode(coalesce(p.proacl, acldefault('f', p.proowner))) a ORDER BY a.grantee) \
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE {ns} AND {} \
         AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_proc'::regclass AND d.objid = p.oid AND d.deptype = 'i') ORDER BY 1, 2, p.oid",
        not_ext("pg_proc", "p.oid")
    );
    // Who gets every new function, besides PUBLIC and the owner.
    let given: Vec<String> = rows(tx, "SELECT DISTINCT pg_get_userbyid(a.grantee)::text FROM pg_default_acl d, aclexplode(d.defaclacl) a WHERE d.defaclobjtype = 'f' AND a.grantee <> 0 ORDER BY 1").await?.iter().map(|r| r.get(0)).collect();
    let defaults = !rows(tx, "SELECT 1 FROM pg_default_acl WHERE defaclobjtype = 'f' LIMIT 1").await?.is_empty();
    for r in rows(tx, &funcs).await? {
        let name = qn(&r, 0);
        match r.get::<_, Option<String>>(3) {
            Some(def) if included(ds, &name) => {
                cat.functions.push((name, def));
                let owner: String = r.get(4);
                let (roles, others): (Vec<Option<String>>, Vec<bool>) = (r.get(5), r.get(6));
                let revoked = [None, Some(owner.clone())].into_iter().chain(given.iter().filter(|g| **g != owner).cloned().map(Some)).filter(|g| !roles.contains(g)).collect();
                // A new function gives these to its owner and to PUBLIC.
                let usual = |g: &Option<String>| g.as_ref() == Some(&owner) || (g.is_none() && !defaults);
                let granted = roles.iter().cloned().zip(others).filter(|(g, _)| !usual(g)).collect();
                cat.function_rights.push(FunctionRights { owner, granted, revoked });
            }
            None if included(ds, &name) => warnings.push(open_schema_core::tr!("Funzione {name}: aggregati e funzioni window non sono letti", "Function {name}: aggregates and window functions are not read")),
            _ => {}
        }
    }
    let owners = format!("SELECT n.nspname::text, t.typname::text, pg_get_userbyid(t.typowner)::text FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace WHERE {ns} ORDER BY 1, 2");
    let mut owner_of: HashMap<QName, String> = rows(tx, &owners).await?.iter().map(|r| (qn(r, 0), r.get(2))).collect();
    cat.type_owners = cat.types.iter().filter_map(|t| Some((t.name.clone(), owner_of.remove(&t.name)?))).collect();
    let comments = format!(
        "SELECT n.nspname::text, p.proname::text, format('COMMENT ON %s %I.%I(%s) IS %L;', CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, n.nspname, p.proname, pg_get_function_identity_arguments(p.oid), obj_description(p.oid, 'pg_proc')) \
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE {ns} AND p.prokind IN ('f', 'p') AND obj_description(p.oid, 'pg_proc') IS NOT NULL AND {} \
         UNION ALL SELECT n.nspname::text, t.typname::text, format('COMMENT ON TYPE %I.%I IS %L;', n.nspname, t.typname, obj_description(t.oid, 'pg_type')) \
         FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace WHERE {ns} AND obj_description(t.oid, 'pg_type') IS NOT NULL AND {} \
         UNION ALL SELECT n.nspname::text, c.relname::text, format('COMMENT ON SEQUENCE %I.%I IS %L;', n.nspname, c.relname, obj_description(c.oid, 'pg_class')) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {ns} AND c.relkind = 'S' AND obj_description(c.oid, 'pg_class') IS NOT NULL AND {} \
         AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'i') ORDER BY 1, 2, 3",
        not_ext("pg_proc", "p.oid"),
        not_ext("pg_type", "t.oid"),
        not_ext("pg_class", "c.oid")
    );
    for r in rows(tx, &comments).await? {
        if included(ds, &qn(&r, 0)) {
            cat.comments.push((qn(&r, 0), r.get(2)));
        }
    }
    Ok(cat)
}

/// The schemas of the database with their number of tables (system schemas and extension members left out):
/// one small query, so Sync can ask which schemas to read before reading them.
pub async fn schema_names(c: &mut Reader) -> Result<Vec<(String, u32)>, String> {
    let tx = c.read_only().await?;
    let sql = format!("SELECT n.nspname::text, count(c.oid) FILTER (WHERE c.relkind IN ('r', 'p'))::int4 FROM pg_namespace n LEFT JOIN pg_class c ON c.relnamespace = n.oid WHERE {NS} AND {} GROUP BY 1 ORDER BY 1", not_ext("pg_namespace", "n.oid"));
    let out = rows(&tx, &sql).await.map(|r| r.iter().map(|r| (r.get::<_, String>(0), r.get::<_, i32>(1).max(0) as u32)).collect());
    let _ = tx.rollback().await;
    out
}

/// Reads the schema of the database in one `READ ONLY`, `REPEATABLE READ` transaction as Schema SQL
/// text parsed with the same parser as the Project. `grants`: also read the GRANTs on tables and
/// views. `Err` is only for connection and query errors: a statement the parser rejects is left out
/// and reported in the warnings (Italian, user-facing), together with the objects not read.
pub async fn introspect(c: &mut Reader, ds: &Datasource, grants: bool) -> Result<(Schema, Vec<String>), String> {
    read_schema(c.link(), ds, grants).await.map(|r| (r.schema, r.warnings))
}

/// [`introspect`] on either connection: Apply reads the database again on the one that writes.
pub(crate) async fn read_schema(c: &mut Link, ds: &Datasource, grants: bool) -> Result<ReadSchema, String> {
    let mut warnings = vec![];
    let tx = c.read_only().await?;
    // As pg_dump: with an empty search path every name the server prints is schema-qualified, like the Project's.
    tx.batch_execute("SET LOCAL search_path = ''").await.map_err(|e| crate::connect::error_text(&e))?;
    let cat = read_catalog(&tx, ds, grants, &mut warnings).await?;
    let others = not_read(&tx, ds, grants).await?;
    if !others.is_empty() {
        let others = others.join(", ");
        warnings.push(open_schema_core::tr!("Nel database, non letti e non confrontati: {others}", "In the database, neither read nor compared: {others}"));
    }
    // Nothing to commit. Rolled back now, not on drop: a dropped transaction only queues its ROLLBACK for the connection task, and the locks stay until it runs.
    let _ = tx.rollback().await;
    let mut stmts = vec![];
    for (label, sql) in statements(&cat) {
        match parse_file(&sql) {
            Ok((s, _)) => stmts.extend(s),
            Err(e) => warnings.push(open_schema_core::tr!("{label}: istruzione non leggibile, saltata ({e})", "{label}: statement not readable, skipped ({e})")),
        }
    }
    let (mut schema, issues) = assemble(vec![("schema/db.sql".to_string(), stmts)]);
    let lang = schema.dialect.script_language()?;
    schema.type_owners = cat.type_owners.iter().cloned().collect();
    schema.function_rights = cat.functions.iter().zip(&cat.function_rights).filter_map(|((_, def), r)| Some((lang.function_signature(def)?, r.clone()))).collect();
    warnings.extend(issues.into_iter().filter(|i| i.severity == Severity::Error).map(|i| i.message));
    Ok(ReadSchema { schema, plain: plain_tables(&cat), warnings, commented: vec![] })
}

/// The statements of a partition as a table by itself, when it is text then too, with the name of what belongs to its parent.
fn text_alone(r: &Relation) -> Vec<(Option<String>, Opaque)> {
    let alone = Catalog { relations: vec![Relation { partition_of: None, ..r.clone() }], ..Default::default() };
    let own: Vec<(Option<String>, String)> = statements(&alone).into_iter().map(|(_, sql)| (None, sql)).collect();
    let all: Vec<(Option<String>, String)> = own.into_iter().chain(r.from_parent.iter().map(|(n, sql)| (Some(n.clone()), sql.clone()))).collect();
    let create = all.first().map(|(_, sql)| sql.clone()).unwrap_or_default();
    let one = |(name, sql): &(Option<String>, String)| {
        // A part has its kind next to its table.
        let stmts = [create.as_str(), sql].iter().filter_map(|s| parse_file(s).ok()).flat_map(|(s, _)| s).collect();
        let found = assemble(vec![("schema/db.sql".to_string(), stmts)]).0.opaque.into_iter().nth(1)?;
        matches!(found.kind.as_str(), "table" | "table-part").then_some((name.clone(), found))
    };
    all.iter().filter_map(one).collect()
}

/// The tables that only their options keep as text, without them, and the partitions as tables of their own.
/// Unlogged tables are text anyway.
fn plain_tables(cat: &Catalog) -> Vec<PlainTable> {
    let with_options = cat.relations.iter().filter(|r| r.view.is_none()).map(|r| (r, r.options())).filter(|(r, o)| !o.is_empty() || r.partition_of.is_some());
    with_options
        .filter_map(|(r, options)| {
            let alone = Catalog { relations: vec![Relation { partition_of: None, ..r.without_options() }], ..Default::default() };
            let own: Vec<String> = statements(&alone).into_iter().map(|(_, sql)| sql).chain(r.from_parent.iter().map(|(_, sql)| sql.clone())).collect();
            let stmts = own.iter().filter_map(|sql| parse_file(sql).ok()).flat_map(|(s, _)| s).collect();
            let table = assemble(vec![("schema/db.sql".to_string(), stmts)]).0.tables.remove(&r.name);
            let text = if table.is_none() && r.partition_of.is_some() { text_alone(r) } else { vec![] };
            if table.is_none() && text.is_empty() {
                return None;
            }
            let table = table.unwrap_or_else(|| Table::new(r.name.clone()));
            let attached = r.partition_of.as_ref().map(|(parent, bound)| Attached {
                statement: format!("ALTER TABLE ONLY {} ATTACH PARTITION {} {bound}", quote_qname(parent), quote_qname(&r.name)),
                from_parent: r.from_parent.iter().map(|(n, _)| n.clone()).collect(),
                instants: r.columns.iter().any(|c| c.data_type == "timestamp with time zone" && cat.relations.iter().any(|p| p.name == *parent && p.partition_by == Some(format!("RANGE ({})", quote_ident(&c.name))))),
                text,
            });
            Some(PlainTable { table, options, attached })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVIL: &str = r#"x"; DROP TABLE v; --"#;

    fn column(name: &str, ty: &str) -> ColumnRow {
        ColumnRow { name: name.into(), data_type: ty.into(), not_null: false, identity: String::new(), generated: String::new(), default: None, collation: None, comment: None, sequence: None, storage: None, usual_storage: "PLAIN".into(), compression: None, inherited: false, no_inherit: false, not_valid: false, not_null_name: None }
    }

    fn relation(name: QName) -> Relation {
        Relation { name, unlogged: false, owner: "postgres".into(), comment: None, partition_by: None, partition_of: None, view: None, columns: vec![], constraints: vec![], indexes: vec![], from_parent: vec![], named_pieces: vec![], triggers: vec![], grants: vec![], policies: vec![], row_security: (false, false), options: TableOptions::default() }
    }

    #[test]
    fn hostile_names_and_texts_stay_inside_their_statements() {
        let mut t = relation(QName::new(EVIL, EVIL));
        t.owner = EVIL.into();
        t.comment = Some("it's '); DROP TABLE v; --".into());
        let mut c = column(EVIL, "text");
        c.comment = Some("'; DROP TABLE v; --".into());
        t.columns = vec![c];
        t.constraints = vec![ConstraintRow { name: EVIL.into(), kind: 'f', def: format!("FOREIGN KEY (\"{}\") REFERENCES a.b(id)", EVIL.replace('"', "\"\"")), inherited: false, storage: None }];
        t.grants = vec![GrantRow { role: Some(EVIL.into()), privileges: vec!["SELECT".into()] }, GrantRow { role: None, privileges: vec!["SELECT".into()] }];
        let cat = Catalog {
            old_storage: false,
            schemas: vec![SchemaRow { name: EVIL.into(), comment: Some("it's".into()) }],
            extensions: vec![(EVIL.into(), EVIL.into())],
            types: vec![TypeRow { name: QName::new(EVIL, EVIL), kind: TypeKind::Enum(vec!["it's".into(), "a'); DROP TABLE v; --".into()]) }],
            relations: vec![t],
            ..Default::default()
        };
        let stmts = statements(&cat);
        // schema, comment, extension, type, table, fk, table comment, column comment, owner, 2 grants
        assert_eq!(stmts.len(), 11);
        for (_, s) in &stmts {
            let (parsed, _) = parse_file(s).unwrap();
            assert_eq!(parsed.len(), 1, "{s}");
            assert!(!s.contains("\nDROP") && !s.starts_with("DROP"), "{s}");
        }
        assert_eq!(parse_file(&render(&cat)).unwrap().0.len(), 11);
    }

    #[test]
    fn columns_render_identity_generated_collation_and_defaults() {
        let mut t = relation(QName::new("public", "t"));
        let mut id = column("id", "bigint");
        (id.identity, id.not_null) = ("a".into(), true);
        let mut by = column("n", "integer");
        by.identity = "d".into();
        let mut g = column("g", "integer");
        (g.generated, g.default) = ("s".into(), Some("(n * 2)".into()));
        let mut v = column("v", "integer");
        (v.generated, v.default) = ("v".into(), Some("(n + 1)".into()));
        let mut name = column("Name", "text");
        (name.collation, name.default) = (Some(QName::new("pg_catalog", "C")), Some("'x'::text".into()));
        let mut other = column("o", "text");
        other.collation = Some(QName::new("my schema", "c1"));
        t.columns = vec![id, by, g, v, name, other];
        t.constraints = vec![ConstraintRow { name: "t_pkey".into(), kind: 'p', def: "PRIMARY KEY (id)".into(), inherited: false, storage: None }];
        let sql = render(&Catalog { relations: vec![t], ..Default::default() });
        for want in [
            "id bigint GENERATED ALWAYS AS IDENTITY NOT NULL",
            "n integer GENERATED BY DEFAULT AS IDENTITY",
            "g integer GENERATED ALWAYS AS ((n * 2)) STORED",
            "v integer GENERATED ALWAYS AS ((n + 1)) VIRTUAL",
            "\"Name\" text COLLATE \"C\" DEFAULT 'x'::text",
            "o text COLLATE \"my schema\".c1",
            "CONSTRAINT t_pkey PRIMARY KEY (id)",
            "ALTER TABLE public.t OWNER TO postgres;",
        ] {
            assert!(sql.contains(want), "{want}\n{sql}");
        }
        assert_eq!(parse_file(&sql).unwrap().0.len(), 2);
    }

    #[test]
    fn partitions_views_and_sequences_render() {
        let mut parent = relation(QName::new("public", "p"));
        parent.columns = vec![column("d", "date")];
        parent.partition_by = Some("RANGE (d)".into());
        let mut child = relation(QName::new("public", "p1"));
        child.partition_of = Some((parent.name.clone(), "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')".into()));
        let mut view = relation(QName::new("public", "v"));
        view.view = Some(View { materialized: true, options: None, query: " SELECT 1 AS x;".into() });
        let cat = Catalog {
            old_storage: false,
            sequences: vec![SequenceRow { name: QName::new("public", "s"), data_type: "integer".into(), numbers: ["1".into(), "1".into(), "1".into(), "100".into(), "1".into()], cycle: true, unlogged: false, owner: "postgres".into(), owned_by: Some((parent.name.clone(), "d".into())) }],
            relations: vec![parent, child, view],
            ..Default::default()
        };
        let sql = render(&cat);
        for want in [
            "CREATE TABLE public.p (\n  d date\n) PARTITION BY RANGE (d);",
            "CREATE TABLE public.p1 PARTITION OF public.p FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');",
            "CREATE MATERIALIZED VIEW public.v AS SELECT 1 AS x;",
            "CREATE SEQUENCE public.s AS integer INCREMENT BY 1 MINVALUE 1 MAXVALUE 100 START WITH 1 CACHE 1 CYCLE;",
            "ALTER SEQUENCE public.s OWNED BY public.p.d;",
        ] {
            assert!(sql.contains(want), "{want}\n{sql}");
        }
        assert!(parse_file(&sql).is_ok());
    }
}
