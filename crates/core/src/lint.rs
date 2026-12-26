//! Lint rules and "find usages" (SPEC §3.3). Computed from the model after every change; the
//! reader's own issues (invalid files, bad annotations, orphan entities) are added by the Project.

use crate::model::*;
use crate::project::config::Config;
use crate::project::Diagram;
use crate::sql::pg::{is_reserved, quote_ident};
use crate::sql::rewrite::{expr_uses_column, index_uses_column};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Types Postgres knows without extensions (canonical short spelling, without modifiers).
const BUILTIN_TYPES: &[&str] = &[
    "smallint", "integer", "bigint", "numeric", "decimal", "real", "double precision", "float", "smallserial", "serial", "bigserial", "money", "char",
    "character", "varchar", "character varying", "bpchar", "text", "bytea", "timestamp", "timestamptz", "date", "time", "timetz", "interval", "boolean",
    "bit", "varbit", "bit varying", "point", "line", "lseg", "box", "path", "polygon", "circle", "cidr", "inet", "macaddr", "macaddr8", "tsvector",
    "tsquery", "uuid", "xml", "json", "jsonb", "jsonpath", "int4range", "int8range", "numrange", "tsrange", "tstzrange", "daterange", "int4multirange",
    "int8multirange", "nummultirange", "tsmultirange", "tstzmultirange", "datemultirange", "oid", "regclass", "regproc", "regprocedure", "regtype",
    "regconfig", "regnamespace", "regrole", "name", "\"char\"", "pg_lsn", "txid_snapshot", "pg_snapshot", "int2", "int4", "int8", "float4", "float8", "bool",
    "xid", "xid8", "cid", "tid", "regoper", "regoperator", "regcollation", "regdictionary", "refcursor", "int2vector", "oidvector", "aclitem", "record",
    "pg_node_tree", "pg_ndistinct", "pg_dependencies", "pg_mcv_list", "anyarray", "anyelement", "gtsvector", "time with time zone",
    "time without time zone", "timestamp with time zone", "timestamp without time zone",
];

/// Types that come with an extension.
const EXTENSION_TYPES: &[(&str, &str)] = &[
    ("citext", "citext"), ("hstore", "hstore"), ("ltree", "ltree"), ("lquery", "ltree"), ("cube", "cube"), ("geometry", "postgis"),
    ("geography", "postgis"), ("box2d", "postgis"), ("vector", "vector"), ("halfvec", "vector"), ("sparsevec", "vector"),
];

/// What to write instead of types other databases use.
const SUGGESTIONS: &[(&str, &str)] = &[
    ("datetime", "timestamptz"), ("datetime2", "timestamp"), ("smalldatetime", "timestamp"), ("datetimeoffset", "timestamptz"), ("nvarchar", "varchar"),
    ("nchar", "char"), ("ntext", "text"), ("tinyint", "smallint"), ("mediumint", "integer"), ("double", "double precision"), ("longtext", "text"),
    ("mediumtext", "text"), ("tinytext", "text"), ("blob", "bytea"), ("longblob", "bytea"), ("mediumblob", "bytea"), ("varbinary", "bytea"),
    ("binary", "bytea"), ("image", "bytea"), ("uniqueidentifier", "uuid"), ("string", "text"), ("number", "numeric"), ("varchar2", "varchar"),
    ("clob", "text"), ("bit(1)", "boolean"), ("year", "smallint"), ("enum", "text"), ("int unsigned", "bigint"),
];

/// Rule id, default level (`None` = off by default).
pub const RULES: &[(&str, Option<Severity>)] = &[
    ("unknown-type", Some(Severity::Error)),
    ("missing-reference", Some(Severity::Error)),
    ("fk-type-mismatch", Some(Severity::Error)),
    ("duplicate-name", Some(Severity::Error)),
    ("name-too-long", Some(Severity::Error)),
    ("no-primary-key", Some(Severity::Warning)),
    ("fk-without-index", Some(Severity::Warning)),
    ("reserved-word", Some(Severity::Warning)),
    ("redundant-index", Some(Severity::Warning)),
    ("stale-reference", Some(Severity::Warning)),
    ("no-comment", Some(Severity::Info)),
    ("naming", None),
];

/// The configured level of each rule: `lint: { rule: off | info | warning | error | { level: … } }`.
fn levels(config: &Config) -> BTreeMap<&'static str, Option<Severity>> {
    let mut out: BTreeMap<&'static str, Option<Severity>> = RULES.iter().copied().collect();
    let Some(serde_norway::Value::Mapping(m)) = config.other.get("lint") else { return out };
    for (k, v) in m {
        let Some(rule) = k.as_str().and_then(|k| RULES.iter().find(|(r, _)| *r == k)).map(|(r, _)| *r) else { continue };
        let level = match v {
            serde_norway::Value::Mapping(inner) => inner.get("level").and_then(|l| l.as_str()).map(str::to_string),
            serde_norway::Value::Bool(false) => Some("off".into()),
            other => other.as_str().map(str::to_string),
        };
        let level = match level.as_deref() {
            Some("off") => None,
            Some("info") => Some(Severity::Info),
            Some("warning") => Some(Severity::Warning),
            Some("error") => Some(Severity::Error),
            _ => continue,
        };
        out.insert(rule, level);
    }
    out
}

/// `@lint-ignore <rule> [reason]` on the object.
fn ignored(annotations: &[Annotation], rule: &str) -> bool {
    annotations.iter().any(|a| a.key() == Some("lint-ignore") && a.value().split_whitespace().next() == Some(rule))
}

/// A type's base name: without modifiers, array brackets (`[]`, `[3]`), interval fields and
/// `pg_catalog.`.
fn base_type(t: &str) -> String {
    let t = t.trim();
    let t = t.split('[').next().unwrap_or(t).trim();
    let t = t.split('(').next().unwrap_or(t).trim();
    let t = t.strip_prefix("pg_catalog.").unwrap_or(t);
    if t == "interval" || t.starts_with("interval ") { "interval".into() } else { t.to_string() }
}

/// What lint needs from a statement kept as text, parsed once and cached by its text: projects
/// with hundreds of views would otherwise be re-parsed on every edit.
#[derive(Default)]
struct TextFacts {
    relations: BTreeSet<QName>,
    attached: Vec<QName>,
    /// `CREATE DOMAIN x AS <base>`: the base type.
    domain_base: Option<String>,
}

fn facts(sql: &str) -> std::sync::Arc<TextFacts> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, Arc<TextFacts>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(f) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(sql) {
        return f.clone();
    }
    let mut f = TextFacts { relations: crate::ddl::relations(sql), ..Default::default() };
    if let Ok(parsed) = pg_query::parse(sql, 0) {
        use pg_query::NodeEnum;
        for st in &parsed.protobuf.stmts {
            match st.stmt.as_ref().and_then(|n| n.node.as_ref()) {
                Some(NodeEnum::AlterTableStmt(a)) => {
                    for cmd in &a.cmds {
                        if let Some(NodeEnum::AlterTableCmd(c)) = &cmd.node
                            && let Some(NodeEnum::PartitionCmd(p)) = c.def.as_ref().and_then(|d| d.node.as_ref())
                            && let Some(rv) = &p.name
                        {
                            let q = crate::sql::pg::qname(rv);
                            f.attached.push(if rv.schemaname.is_empty() { QName::new("public", &q.name) } else { q });
                        }
                    }
                }
                Some(NodeEnum::CreateDomainStmt(d)) => f.domain_base = d.type_name.as_ref().and_then(|t| crate::sql::pg::deparse_type(t).ok()),
                _ => {}
            }
        }
    }
    let f = Arc::new(f);
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() > 50_000 {
        c.clear(); // shortcut: crude bound on memory; an LRU is overkill for statement texts
    }
    c.insert(sql.to_string(), f.clone());
    f
}

/// Relations a statement kept as text names (cached).
pub(crate) fn relations_of(sql: &str) -> BTreeSet<QName> {
    facts(sql).relations.clone()
}

/// Types an FK can join with an equality Postgres has (integer sizes together, text with varchar);
/// domains count as their base type, user types by their qualified name.
fn fk_family(t: &str, domains: &BTreeMap<QName, String>, user: &BTreeSet<QName>, depth: u8) -> String {
    let base = base_type(t);
    let (schema, name) = type_name(&base);
    let q = QName::new(schema.clone().unwrap_or_else(|| "public".into()), &name);
    if let Some(inner) = domains.get(&q).filter(|_| depth < 8) {
        return fk_family(inner, domains, user, depth + 1);
    }
    if schema.is_some() || base.contains('"') || user.contains(&q) {
        return q.to_string();
    }
    match base.as_str() {
        "smallint" | "integer" | "bigint" | "serial" | "bigserial" | "smallserial" | "int2" | "int4" | "int8" | "int" => "integer".into(),
        "text" | "varchar" | "character varying" => "text".into(),
        "decimal" => "numeric".into(),
        other => other.to_string(),
    }
}

/// A type name as (schema, name), quotes removed: `"Name"` → (None, Name), `store.kind` → (store, kind).
fn type_name(base: &str) -> (Option<String>, String) {
    let mut parts = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut chars = base.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cur.push('"');
            }
            '"' => {
                quoted = !quoted;
                was_quoted = true;
            }
            '.' if !quoted => {
                parts.push(if was_quoted { std::mem::take(&mut cur) } else { std::mem::take(&mut cur).to_lowercase() });
                was_quoted = false;
            }
            c => cur.push(c),
        }
    }
    parts.push(if was_quoted { cur } else { cur.to_lowercase() });
    match parts.len() {
        1 => (None, parts.remove(0)),
        _ => {
            let name = parts.pop().unwrap_or_default();
            (parts.pop(), name)
        }
    }
}

/// Tables attached as partitions (`ALTER TABLE p ATTACH PARTITION t …`): their keys are the parent's.
fn partitions(schema: &Schema) -> BTreeSet<QName> {
    schema.opaque.iter().flat_map(|o| facts(&o.sql).attached.clone()).collect()
}

/// The column list of an index definition is just its columns (no operator class, order,
/// collation or expression), so two such indexes can be compared by their columns.
fn plain_columns(i: &Index) -> bool {
    let d = &i.definition;
    let Some(open) = d.find(" (").map(|p| p + 2) else { return false };
    let Some(close) = d[open..].find(')').map(|p| p + open) else { return false };
    !i.unique && !d.contains(" WHERE ") && !d.contains(" USING ") && !d.contains(" INCLUDE ") && d[open..close] == crate::sql::pg::quote_list(&i.columns)
}

fn rank(s: Severity) -> u8 {
    match s {
        Severity::Info => 0,
        Severity::Warning => 1,
        Severity::Error => 2,
    }
}

fn is_snake(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit())
}

struct Out<'a> {
    levels: BTreeMap<&'static str, Option<Severity>>,
    files: &'a BTreeMap<QName, String>,
    issues: Vec<Issue>,
}

impl Out<'_> {
    fn push(&mut self, rule: &'static str, table: Option<&Table>, column: Option<&Column>, object: String, message: String, fix: Option<String>) {
        self.push_at_most(rule, Severity::Error, table, column, object, message, fix);
    }

    /// As `push`, but never above `max` (a guess is not an error).
    #[allow(clippy::too_many_arguments)]
    fn push_at_most(&mut self, rule: &'static str, max: Severity, table: Option<&Table>, column: Option<&Column>, object: String, message: String, fix: Option<String>) {
        let Some(Some(configured)) = self.levels.get(rule).copied() else { return };
        let severity = if rank(configured) > rank(max) { max } else { configured };
        if table.is_some_and(|t| ignored(&t.annotations, rule)) || column.is_some_and(|c| ignored(&c.annotations, rule)) {
            return;
        }
        let file = table.and_then(|t| self.files.get(&t.name).cloned());
        self.issues.push(Issue { severity, code: rule.into(), message, file, line: None, object: Some(object), fix });
    }
}

/// Every lint issue of the model.
pub fn lint(schema: &Schema, config: &Config) -> Vec<Issue> {
    let mut out = Out { levels: levels(config), files: &schema.table_sources, issues: vec![] };
    // Every table and view is also a row type.
    let user_types: BTreeSet<QName> = schema
        .opaque
        .iter()
        .filter(|o| matches!(o.kind.as_str(), "type" | "view" | "table"))
        .filter_map(|o| o.name.clone())
        .chain(schema.tables.keys().cloned())
        .collect();
    let domains: BTreeMap<QName, String> = schema.opaque.iter().filter(|o| o.kind == "type").filter_map(|o| Some((o.name.clone()?, facts(&o.sql).domain_base.clone()?))).collect();
    let extensions: BTreeSet<String> = schema.opaque.iter().filter(|o| o.kind == "extension").filter_map(|o| o.name.as_ref().map(|n| n.name.clone())).collect();
    // An extension this list does not know may bring types: unknown ones are then only a warning.
    let unknown_extension = extensions.iter().find(|e| !EXTENSION_TYPES.iter().any(|(_, x)| x == e));
    let opaque_tables: BTreeSet<&QName> = schema.opaque.iter().filter(|o| o.kind == "table").filter_map(|o| o.name.as_ref()).collect();
    let partitions = partitions(schema);

    for (q, t) in &schema.tables {
        let tname = q.to_string();
        let col_obj = |c: &Column| format!("{tname}.{}", c.name);

        // Name rules: the table itself, then each column (reported on the column, so that
        // `@lint-ignore` on one column does not silence the others).
        for (name, what, column) in std::iter::once((&q.name, crate::lang::pick("tabella", "table"), None)).chain(t.columns.iter().map(|c| (&c.name, crate::lang::pick("colonna", "column"), Some(c)))) {
            let object = column.map(col_obj).unwrap_or_else(|| tname.clone());
            if name.len() > 63 {
                out.push("name-too-long", Some(t), column, object.clone(), crate::tr!("Nome di {what} oltre 63 byte: Postgres lo tronca", "Name of the {what} over 63 bytes: Postgres truncates it"), None);
            }
            if quote_ident(name) != *name && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && is_reserved(name) {
                out.push("reserved-word", Some(t), column, object.clone(), crate::tr!("{name} è una parola riservata: va sempre scritta tra virgolette", "{name} is a reserved word: it must always be written in quotes"), None);
            }
            if !is_snake(name) {
                out.push("naming", Some(t), column, object, crate::tr!("{name} non è in snake_case", "{name} is not in snake_case"), None);
            }
        }
        for name in t.constraints.iter().map(|c| &c.name).chain(t.indexes.iter().map(|i| &i.name)).chain(t.foreign_keys.iter().map(|f| &f.name)) {
            if name.len() > 63 {
                out.push("name-too-long", Some(t), None, tname.clone(), crate::tr!("{name}: nome oltre 63 byte", "{name}: name over 63 bytes"), None);
            }
        }

        for c in &t.columns {
            let base = base_type(&c.data_type);
            let (ty_schema, ty_name) = type_name(&base);
            let known = BUILTIN_TYPES.contains(&base.as_str())
                || user_types.iter().any(|u| u.name == ty_name && ty_schema.as_ref().is_none_or(|s| *s == u.schema));
            if known {
                continue;
            }
            if let Some((_, ext)) = EXTENSION_TYPES.iter().find(|(ty, _)| *ty == ty_name) {
                if !extensions.contains(*ext) {
                    out.push("unknown-type", Some(t), Some(c), col_obj(c), crate::tr!("{base} richiede l'estensione {ext}", "{base} needs the extension {ext}"), None);
                }
                continue;
            }
            let lower = c.data_type.to_lowercase();
            let fix = SUGGESTIONS.iter().find(|(from, _)| *from == base || *from == lower).map(|(_, to)| to.to_string());
            let hint = fix.as_ref().map(|f| crate::tr!(": usa {f}", ": use {f}")).unwrap_or_default();
            match unknown_extension {
                Some(ext) if fix.is_none() => out.push_at_most("unknown-type", Severity::Warning, Some(t), Some(c), col_obj(c), crate::tr!("{} non è un tipo noto: forse viene dall'estensione {ext}", "{} is not a known type: it may come from the extension {ext}", c.data_type), None),
                _ => out.push("unknown-type", Some(t), Some(c), col_obj(c), crate::tr!("{} non è un tipo PostgreSQL{hint}", "{} is not a PostgreSQL type{hint}", c.data_type), fix),
            }
        }

        let partition = partitions.contains(q);
        if !partition && !t.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PrimaryKey { .. })) {
            out.push("no-primary-key", Some(t), None, tname.clone(), crate::lang::pick("Tabella senza chiave primaria", "Table without a primary key").into(), None);
        }
        if !partition && t.comment.is_none() {
            out.push("no-comment", Some(t), None, tname.clone(), crate::lang::pick("Tabella senza commento", "Table without a comment").into(), None);
        }

        // Leading columns of every index, primary key and UNIQUE: what an FK can use.
        let mut keys: Vec<&[String]> = t.indexes.iter().map(|i| i.columns.as_slice()).collect();
        for c in &t.constraints {
            if let ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } = &c.kind {
                keys.push(columns);
            }
        }
        for f in &t.foreign_keys {
            let fk_obj = format!("{tname}.{}", f.name);
            for col in f.columns.iter().filter(|c| !t.columns.iter().any(|x| x.name == **c)) {
                out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: la colonna {col} non esiste", "FK {}: the column {col} does not exist", f.name), None);
            }
            let target = schema.tables.get(&f.ref_table);
            match target {
                None if opaque_tables.contains(&f.ref_table) => {}
                None => out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: la tabella {} non esiste nel Progetto", "FK {}: the table {} does not exist in the Project", f.name, f.ref_table), None),
                Some(target) => {
                    for (col, rcol) in f.columns.iter().zip(&f.ref_columns) {
                        let (Some(a), Some(b)) = (t.columns.iter().find(|x| x.name == *col), target.columns.iter().find(|x| x.name == *rcol)) else {
                            if !target.columns.iter().any(|x| x.name == *rcol) {
                                out.push("missing-reference", Some(t), None, fk_obj.clone(), crate::tr!("FK {}: {}.{rcol} non esiste", "FK {}: {}.{rcol} does not exist", f.name, f.ref_table), None);
                            }
                            continue;
                        };
                        if fk_family(&a.data_type, &domains, &user_types, 0) != fk_family(&b.data_type, &domains, &user_types, 0) {
                            out.push(
                                "fk-type-mismatch",
                                Some(t),
                                Some(a),
                                col_obj(a),
                                crate::tr!("FK {}: {} è {} ma {}.{} è {}", "FK {}: {} is {} but {}.{} is {}", f.name, a.name, a.data_type, f.ref_table, b.name, b.data_type),
                                Some(b.data_type.clone()),
                            );
                        }
                    }
                }
            }
            if !keys.iter().any(|k| k.len() >= f.columns.len() && k[..f.columns.len()] == f.columns[..]) {
                out.push("fk-without-index", Some(t), None, fk_obj, crate::tr!("FK {}: nessun indice su ({}): join e cancellazioni lente", "FK {}: no index on ({}): slow joins and deletes", f.name, f.columns.join(", ")), None);
            }
        }

        // An index whose columns lead another index, or equal a key, adds nothing.
        for i in t.indexes.iter().filter(|i| !i.columns.is_empty() && plain_columns(i)) {
            let covered = t.indexes.iter().any(|o| o.name != i.name && plain_columns(o) && o.columns.len() > i.columns.len() && o.columns[..i.columns.len()] == i.columns[..])
                || t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } if *columns == i.columns));
            if covered {
                out.push("redundant-index", Some(t), None, format!("{tname}.{}", i.name), crate::tr!("Indice {} ridondante: le sue colonne sono già indicizzate", "Redundant index {}: its columns are already indexed", i.name), None);
            }
        }
    }

    // Relation names are unique per schema in Postgres.
    let mut owners: BTreeMap<QName, Vec<String>> = BTreeMap::new();
    for (q, t) in &schema.tables {
        owners.entry(q.clone()).or_default().push(crate::tr!("tabella {q}", "table {q}"));
        for c in &t.constraints {
            if matches!(c.kind, ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. }) {
                owners.entry(QName::new(&q.schema, &c.name)).or_default().push(crate::tr!("vincolo di {q}", "constraint of {q}"));
            }
        }
        for i in &t.indexes {
            owners.entry(QName::new(&q.schema, &i.name)).or_default().push(crate::tr!("indice di {q}", "index of {q}"));
        }
    }
    for o in schema.opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "sequence") && crate::project::layout::stmt_rank(&o.sql) == 0) {
        if let Some(n) = &o.name {
            owners.entry(n.clone()).or_default().push(format!("{} {n}", o.kind));
        }
    }
    for (name, list) in owners.iter().filter(|(_, l)| l.len() > 1) {
        let table = list.iter().find_map(|l| l.rsplit(' ').next().and_then(|q| q.split_once('.')).and_then(|(s, n)| schema.tables.get(&QName::new(s, n))));
        out.push("duplicate-name", table, None, name.to_string(), crate::tr!("Nome {name} usato da più oggetti: {}", "Name {name} used by more than one object: {}", list.join(", ")), None);
    }

    // Column names are unique per table (a hand edit can repeat one; Postgres refuses it).
    for (q, t) in &schema.tables {
        let mut seen = std::collections::BTreeSet::new();
        for c in t.columns.iter().filter(|c| !seen.insert(c.name.as_str())) {
            out.push("duplicate-name", Some(t), Some(c), format!("{q}.{}", c.name), crate::tr!("Colonna {} ripetuta in {q}", "Column {} repeated in {q}", c.name), None);
        }
    }

    // Views and triggers that still name a table under a name it had before (`@prior`).
    let priors: BTreeMap<QName, &QName> = schema
        .tables
        .iter()
        .flat_map(|(q, t)| t.annotations.iter().filter(|a| a.key() == Some("prior")).map(move |a| (QName::new(&q.schema, a.value()), q)))
        .collect();
    for o in schema.opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "trigger" | "function")) {
        for r in relations_of(&o.sql) {
            if schema.tables.contains_key(&r) {
                continue;
            }
            if let Some(now) = priors.get(&r) {
                let obj = o.name.as_ref().map(|n| n.to_string()).unwrap_or_default();
                out.push("stale-reference", None, None, obj.clone(), crate::tr!("{} {obj} usa ancora {r}, ora {now}: va aggiornato a mano", "{} {obj} still uses {r}, now {now}: update it by hand", o.kind), Some(now.to_string()));
            }
        }
    }

    out.issues.sort_by(|a, b| (&a.object, &a.code, &a.message).cmp(&(&b.object, &b.code, &b.message)));
    out.issues.dedup();
    out.issues
}

/// Something that uses a table or a column.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// `fk-out`, `fk-in`, `index`, `check`, `trigger`, `view`, `function`, `diagram`.
    pub kind: String,
    /// The using object (`schema.table`, `schema.view`, a diagram path…).
    pub object: String,
    pub detail: String,
    /// False when found by text search only ("possible use").
    pub exact: bool,
}

/// Everything that uses `table` (or one of its columns).
pub fn usages(schema: &Schema, diagrams: &BTreeMap<String, Diagram>, table: &QName, column: Option<&str>) -> Vec<Usage> {
    let mut out = vec![];
    let u = |kind: &str, object: String, detail: String, exact: bool| Usage { kind: kind.into(), object, detail, exact };
    let Some(t) = schema.tables.get(table) else { return out };
    let has = |cols: &[String]| column.is_none_or(|c| cols.iter().any(|x| x == c));
    for f in t.foreign_keys.iter().filter(|f| has(&f.columns)) {
        out.push(u("fk-out", f.ref_table.to_string(), format!("{} ({}) → {} ({})", f.name, f.columns.join(", "), f.ref_table, f.ref_columns.join(", ")), true));
    }
    for (q, other) in &schema.tables {
        for f in other.foreign_keys.iter().filter(|f| f.ref_table == *table && has(&f.ref_columns)) {
            out.push(u("fk-in", q.to_string(), format!("{} ({}) → ({})", f.name, f.columns.join(", "), f.ref_columns.join(", ")), true));
        }
    }
    for i in t.indexes.iter().filter(|i| column.is_none_or(|c| i.columns.iter().any(|x| x == c) || index_uses_column(&i.definition, c))) {
        out.push(u("index", table.to_string(), i.name.clone(), true));
    }
    for c in &t.constraints {
        let uses = match &c.kind {
            ConstraintKind::Check { expr } => column.is_none_or(|col| expr_uses_column(expr, col)),
            ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => has(columns),
        };
        if uses {
            out.push(u("check", table.to_string(), c.name.clone(), true));
        }
    }
    let word = |sql: &str, w: &str| {
        let lower = sql.to_lowercase();
        let w = w.to_lowercase();
        lower.match_indices(&w).any(|(i, _)| {
            let before = lower[..i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let after = lower[i + w.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            before && after
        })
    };
    // One entry per object: OWNER/COMMENT statements of a view are not uses (triggers rank after
    // CREATE TABLE, so they are kept whatever their rank).
    for o in schema.opaque.iter().filter(|o| o.kind == "trigger" || crate::project::layout::stmt_rank(&o.sql) == 0) {
        let name = o.name.as_ref().map(|n| n.to_string()).unwrap_or_default();
        match o.kind.as_str() {
            "trigger" if o.name.as_ref() == Some(table) && column.is_none_or(|c| word(&o.sql, c)) => out.push(u("trigger", table.to_string(), o.sql.lines().next().unwrap_or("").to_string(), column.is_none())),
            "view" if relations_of(&o.sql).contains(table) => {
                // Columns of a view are only found by text: exact for the table, possible for a column.
                if column.is_none_or(|c| word(&o.sql, c)) {
                    out.push(u("view", name, String::new(), column.is_none()));
                }
            }
            "function" | "other" if word(&o.sql, &table.name) && column.is_none_or(|c| word(&o.sql, c)) => out.push(u("function", name, String::new(), false)),
            _ => {}
        }
    }
    let key = table.to_string();
    for (path, d) in diagrams {
        if d.entities.iter().any(|e| e.table == key) {
            out.push(u("diagram", path.clone(), d.name.clone(), true));
        }
    }
    out
}
