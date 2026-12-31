//! Migration script for Applica (SPEC §5.2) on PostgreSQL: the statements that turn the database schema
//! into the chosen target, ordered by dependencies, with destructive steps marked and read-only impact
//! checks (`SELECT count(*) …`) the datasource layer runs before asking for confirmation.
//!
//! Every identifier goes through `quote_ident`/`quote_qname` and every string through `literal`;
//! expressions and index definitions come from the model, i.e. already deparsed by pg_query.

use super::facts::{self, relations};
use super::language::Sequence;
use super::pg::{deparse_type, literal, quote_ident, quote_qname};
use super::postgres::Postgres;
use super::rewrite::{expr_uses_column, index_uses_column};
use super::same::{default_text, normalize_stmt, owner_apart, owner_statement, role_apart, role_of, sequence};
use super::serial;
use super::script::view_deps;
use super::write::{column_line, column_not_valid, has_not_null, constraint_line, create_statement, fk_statement, new_column_line, not_valid_statements, terminate};
use crate::compare::{grants, object_name, rename_column_in, rename_table_in, sequence_owners, ItemKey, Part};
use crate::ddl::topo;
use crate::model::*;
use crate::plan::{Impact, Phase, PlanOptions, Renames, Step};
use crate::project::layout::stmt_rank;
use pg_query::protobuf::{FunctionParameterMode, TypeName};
use pg_query::protobuf::Node;
use pg_query::NodeEnum;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn st(sql: String, item: &ItemKey) -> Step {
    Step { sql: terminate(&sql), item: Some(item.id()), destructive: false, note: None, phase: Phase::Inside, restores: false, impact: None }
}

fn destructive(mut s: Step, note: &str, impact: Option<Impact>) -> Step {
    s.destructive = true;
    s.note = Some(note.to_string());
    s.impact = impact;
    s
}

fn count(sql: String, message: &str) -> Option<Impact> {
    Some(Impact { sql, message: message.to_string() })
}

fn key(q: &QName, part: Part) -> ItemKey {
    ItemKey::new(q.clone(), part)
}

/// `base(args)`, e.g. `varchar(10)` → (`varchar`, [10]).
fn type_parts(t: &str) -> (&str, Vec<u32>) {
    match t.split_once('(') {
        Some((b, rest)) => (b, rest.trim_end_matches(')').split(',').filter_map(|x| x.trim().parse().ok()).collect()),
        None => (t, vec![]),
    }
}

/// A type change that keeps every value (and needs no impact check).
pub fn widening(from: &str, to: &str) -> bool {
    if from == to || (to == "text" && !from.ends_with(']')) {
        return true;
    }
    let ((fb, fa), (tb, ta)) = (type_parts(from), type_parts(to));
    let ints = ["smallint", "integer", "bigint"];
    match (fb, tb) {
        (a, b) if ints.contains(&a) && ints.contains(&b) => ints.iter().position(|x| *x == a) <= ints.iter().position(|x| *x == b),
        ("varchar" | "char", "varchar") => ta.is_empty() || fa.first().zip(ta.first()).is_some_and(|(f, t)| t >= f),
        ("numeric", "numeric") => ta.is_empty() || (fa.len() == ta.len() && fa.len() == 2 && ta[0] - ta[1].min(ta[0]) >= fa[0] - fa[1].min(fa[0]) && ta[1] >= fa[1]),
        ("real", "double precision") => true,
        _ => false,
    }
}

/// Length limit of a character type, e.g. `varchar(16)` → 16.
fn char_limit(t: &str) -> Option<u32> {
    match type_parts(t) {
        ("varchar" | "char", a) => a.first().copied(),
        _ => None,
    }
}

fn concurrently(def: &str) -> String {
    for p in ["CREATE UNIQUE INDEX ", "CREATE INDEX "] {
        if let Some(rest) = def.strip_prefix(p) {
            return format!("{p}CONCURRENTLY {rest}");
        }
    }
    def.to_string()
}

/// Statements that remove an object kept as text, or `None` when it cannot be removed automatically.
pub(crate) fn drop_object(kind: &str, name: &QName, stmts: &[&Opaque]) -> Option<Vec<(String, bool)>> {
    let q = quote_qname(name);
    let creates = stmts.iter().filter(|o| stmt_rank(&o.sql) == 0 || kind == "trigger");
    let parsed: Vec<NodeEnum> = creates.filter_map(|o| pg_query::parse(&o.sql, 0).ok()).filter_map(|r| r.protobuf.stmts.first().and_then(|s| s.stmt.clone()).and_then(|n| n.node)).collect();
    Some(match kind {
        "view" => {
            let mat = stmts.iter().any(|o| o.sql.trim_start().to_uppercase().starts_with("CREATE MATERIALIZED VIEW"));
            vec![(format!("DROP {}VIEW {q}", if mat { "MATERIALIZED " } else { "" }), false)]
        }
        "function" => {
            let mut v = vec![];
            for n in &parsed {
                let NodeEnum::CreateFunctionStmt(f) = n else { return None };
                let mut args = vec![];
                for p in &f.parameters {
                    let Some(NodeEnum::FunctionParameter(p)) = &p.node else { return None };
                    let mode = FunctionParameterMode::try_from(p.mode).ok()?;
                    if matches!(mode, FunctionParameterMode::FuncParamOut | FunctionParameterMode::FuncParamTable) {
                        continue;
                    }
                    args.push(deparse_type(p.arg_type.as_ref()?).ok()?);
                }
                v.push((format!("DROP {} {q}({})", if f.is_procedure { "PROCEDURE" } else { "FUNCTION" }, args.join(", ")), false));
            }
            if v.is_empty() {
                return None;
            }
            v
        }
        "trigger" => {
            let mut v = vec![];
            for n in &parsed {
                let NodeEnum::CreateTrigStmt(t) = n else { continue };
                v.push((format!("DROP TRIGGER {} ON {q}", quote_ident(&t.trigname)), false));
            }
            v
        }
        "type" => {
            let domain = parsed.iter().any(|n| matches!(n, NodeEnum::CreateDomainStmt(_)));
            vec![(format!("DROP {} {q}", if domain { "DOMAIN" } else { "TYPE" }), true)]
        }
        "sequence" => vec![(format!("DROP SEQUENCE {q}"), true)],
        "extension" => vec![(format!("DROP EXTENSION {}", quote_ident(&name.name)), false)],
        "schema" => vec![(format!("DROP SCHEMA {}", quote_ident(&name.name)), false)],
        "table" => vec![(format!("DROP TABLE {q}"), true)],
        _ => return None,
    })
}

/// The `CREATE FUNCTION` as `CREATE OR REPLACE`, which keeps the privileges, the owner and what uses the function.
fn replacing(sql: &str) -> String {
    let mut words = sql.split_whitespace();
    let plain = words.next().is_some_and(|w| w.eq_ignore_ascii_case("create")) && words.next().is_some_and(|w| ["function", "procedure"].iter().any(|x| w.eq_ignore_ascii_case(x)));
    if plain { format!("CREATE OR REPLACE{}", &sql.trim_start()["create".len()..]) } else { sql.to_string() }
}

/// Only statements that create a function: they replace it in place, no drop needed.
fn replaces_in_place(kind: &str, stmts: &[&Opaque]) -> bool {
    kind == "function" && stmts.iter().filter(|o| stmt_rank(&o.sql) == 0).all(|o| replacing(&o.sql).trim_start().to_uppercase().starts_with("CREATE OR REPLACE"))
}

/// What `CREATE OR REPLACE` cannot change: the returned type, the names of the input parameters that
/// have one, how many of them have a default (there may be more), and the columns made by two or more
/// `OUT`/`TABLE` parameters (any, in a procedure).
struct Returned {
    inputs: Vec<String>,
    defaults: usize,
    returns: String,
    columns: Vec<(String, String)>,
}

/// A type as written in a signature: modifiers do not count, `public` is implied.
pub(crate) fn signature_type(t: &TypeName) -> Option<String> {
    if t.pct_type {
        return None; // the server prints the type it resolved to: nothing to compare with
    }
    let mut names: Vec<&str> = t.names.iter().filter_map(|n| match &n.node { Some(NodeEnum::String(s)) => Some(s.sval.as_str()), _ => None }).collect();
    if names.len() > 1 && matches!(names[0], "pg_catalog" | "public") {
        names.remove(0);
    }
    Some(format!("{}{}{}", if t.setof { "setof " } else { "" }, names.join("."), if t.array_bounds.is_empty() { "" } else { "[]" }))
}

fn returned(o: &Opaque) -> Option<Returned> {
    let node = pg_query::parse(&o.sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node?;
    let NodeEnum::CreateFunctionStmt(f) = node else { return None };
    let (mut inputs, mut columns, mut defaults) = (vec![], vec![], 0);
    for p in &f.parameters {
        let Some(NodeEnum::FunctionParameter(p)) = &p.node else { return None };
        defaults += usize::from(p.defexpr.is_some());
        let mode = FunctionParameterMode::try_from(p.mode).ok()?;
        if !matches!(mode, FunctionParameterMode::FuncParamOut | FunctionParameterMode::FuncParamTable) {
            inputs.push(p.name.clone());
        }
        if matches!(mode, FunctionParameterMode::FuncParamOut | FunctionParameterMode::FuncParamInout | FunctionParameterMode::FuncParamTable) {
            columns.push((p.name.clone(), signature_type(p.arg_type.as_ref()?)?));
        }
    }
    let returns = match &f.return_type {
        Some(t) => signature_type(t)?,
        None => match columns.as_slice() {
            [(_, t)] => t.clone(),
            [] => "void".into(),
            _ => "record".into(),
        },
    };
    if columns.len() < 2 && !f.is_procedure {
        columns.clear(); // the name of a single `OUT` parameter can change
    }
    Some(Returned { inputs, defaults, returns, columns })
}

/// Whether Postgres accepts `new` in place of `old`, which has the same parameter types.
fn keeps_signature(old: &Opaque, new: &Opaque) -> bool {
    match (returned(old), returned(new)) {
        (Some(a), Some(b)) => a.returns == b.returns && a.columns == b.columns && a.defaults <= b.defaults && a.inputs.iter().zip(&b.inputs).all(|(x, y)| x.is_empty() || x == y),
        _ => true,
    }
}

/// The statements that give a new function the owner and the privileges of the one that was there. `drop`: what drops it.
fn give_back(r: &FunctionRights, drop: &[(String, bool)]) -> Vec<String> {
    let Some(function) = drop.first().and_then(|(sql, _)| sql.strip_prefix("DROP ")) else { return vec![] };
    let who = |r: &Option<String>| r.as_ref().map_or(grants::PUBLIC.to_string(), |r| quote_ident(r));
    let mut out = vec![format!("ALTER {function} OWNER TO {}", quote_ident(&r.owner))];
    out.extend(r.revoked.iter().map(|r| format!("REVOKE ALL ON {function} FROM {}", who(r))));
    out.extend(r.granted.iter().map(|(r, others)| format!("GRANT EXECUTE ON {function} TO {}{}", who(r), if *others { " WITH GRANT OPTION" } else { "" })));
    out
}

/// Whether the text of an expression or a statement calls the function `q`.
pub(super) fn calls(sql: &str, q: &QName) -> bool {
    let needle = format!("{}(", quote_ident(&q.name));
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '"';
    sql.match_indices(&needle).any(|(i, _)| match sql[..i].strip_suffix('.') {
        Some(before) => before.strip_suffix(&quote_ident(&q.schema)).is_some_and(|x| !x.ends_with(part)),
        None => !sql[..i].ends_with(part),
    })
}

/// Whether a default, a generated column, a check or an index calls the function.
fn called_by_tables(s: &Schema, q: &QName) -> bool {
    s.tables.values().any(|t| {
        t.columns.iter().any(|c| c.default.iter().chain(c.generated.iter().map(|g| &g.expr)).any(|e| calls(e, q)))
            || t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::Check { expr } if calls(expr, q)))
            || t.indexes.iter().any(|i| calls(&i.definition, q))
    })
}

/// The functions that change and have to be dropped and created again: `CREATE OR REPLACE` cannot make the change.
fn remade_functions(from: &Groups, to: &Groups) -> BTreeSet<QName> {
    let remade = |(kind, q): &(String, QName), old: &[&Opaque]| {
        let Some(new) = to.get(&(kind.clone(), q.clone())).filter(|new| kind == "function" && norm_set(old) != norm_set(new)) else { return false };
        // Each finds one with its parameters, that replaces it in place; the others are new.
        let same = |a: &Opaque, b: &Opaque| drop_object(kind, q, &[a]) == drop_object(kind, q, &[b]) && keeps_signature(a, b);
        // A comment replaces nothing.
        !(replaces_in_place(kind, new) && old.iter().filter(|o| stmt_rank(&o.sql) == 0).all(|a| new.iter().any(|b| same(a, b))))
    };
    from.iter().filter(|(kq, old)| remade(kq, old)).map(|((_, q), _)| q.clone()).collect()
}

/// Whether something that stays in place while the function is dropped depends on it.
fn function_in_use(s: &Schema, q: &QName, stale: &BTreeSet<(String, QName)>) -> bool {
    // Views, triggers and other functions are dropped before the function.
    let in_objects = s.opaque.iter().any(|o| {
        !matches!(o.kind.as_str(), "function" | "grant" | "view" | "trigger") && !o.name.as_ref().is_some_and(|n| stale.contains(&(o.kind.clone(), n.clone()))) && calls(&o.sql, q)
    });
    called_by_tables(s, q) || in_objects
}

/// The single `CREATE` statement of a type or a sequence.
pub(crate) fn created(stmts: &[&Opaque]) -> Option<NodeEnum> {
    let [o] = stmts else { return None };
    pg_query::parse(&o.sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node
}

pub(crate) fn text_of(n: &Node) -> Option<&str> {
    match &n.node {
        Some(NodeEnum::String(s)) => Some(&s.sval),
        _ => None,
    }
}

/// The values of the type, when it is an enum.
fn labels(stmts: &[&Opaque]) -> Option<Vec<String>> {
    match created(stmts)? {
        NodeEnum::CreateEnumStmt(e) => e.vals.iter().map(|n| text_of(n).map(String::from)).collect(),
        _ => None,
    }
}

/// The `ALTER TYPE … ADD VALUE` statements from one enum to another, with the values added; `None`
/// when they are not both enums, or values are removed or change order.
fn add_values(q: &QName, old: &[&Opaque], new: &[&Opaque]) -> Option<Vec<(String, String)>> {
    let (old, new) = (labels(old)?, labels(new)?);
    let mut rest = new.iter();
    if !old.iter().all(|x| rest.any(|y| y == x)) {
        return None;
    }
    let mut done = 0; // old values already behind
    let mut out = vec![];
    for (i, v) in new.iter().enumerate() {
        if old.get(done) == Some(v) {
            done += 1;
            continue;
        }
        let place = match (old.get(done), i.checked_sub(1)) {
            (None, _) => String::new(),
            (Some(_), Some(prev)) => format!(" AFTER {}", literal(&new[prev])),
            (Some(next), None) => format!(" BEFORE {}", literal(next)),
        };
        out.push((format!("ALTER TYPE {} ADD VALUE {}{place}", quote_qname(q), literal(v)), v.clone()));
    }
    Some(out)
}

/// The options of the `ALTER SEQUENCE` from one sequence to another: the current value stays.
/// `None` when it cannot be altered.
fn alter_sequence(a: &Sequence, b: &Sequence) -> Option<Vec<String>> {
    if a.persistence != b.persistence {
        return None;
    }
    let mut v = vec![];
    // With another type Postgres moves a bound that equals the old type's limit: a stated one is written.
    let retyped = a.data_type != b.data_type;
    if retyped {
        let name = match b.data_type.as_str() {
            "int2" => "smallint",
            "int4" => "integer",
            _ => "bigint",
        };
        v.push(format!("AS {name}"));
    }
    if a.increment != b.increment {
        v.push(format!("INCREMENT BY {}", b.increment));
    }
    if a.min != b.min || (retyped && b.bounded.0) {
        v.push(if b.bounded.0 { format!("MINVALUE {}", b.min) } else { "NO MINVALUE".into() });
    }
    if a.max != b.max || (retyped && b.bounded.1) {
        v.push(if b.bounded.1 { format!("MAXVALUE {}", b.max) } else { "NO MAXVALUE".into() });
    }
    if a.start != b.start {
        v.push(format!("START WITH {}", b.start));
    }
    if a.cache != b.cache {
        v.push(format!("CACHE {}", b.cache));
    }
    if a.cycle != b.cycle {
        v.push(if b.cycle { "CYCLE" } else { "NO CYCLE" }.into());
    }
    if a.owned_by != b.owned_by {
        v.push(format!("OWNED BY {}", b.owned_by.as_deref().unwrap_or("NONE")));
    }
    Some(v)
}

/// The `ALTER SEQUENCE` for narrower bounds: Postgres refuses it when the current value is outside
/// them, so then the sequence restarts. `None` when the bounds do not narrow.
fn restart_outside(q: &QName, a: &Sequence, b: &Sequence, alter: &str) -> Option<Step> {
    if b.min <= a.min && b.max >= a.max {
        return None;
    }
    let name = quote_qname(q);
    let (min, max, start) = (b.min, b.max, b.start);
    let sql = format!("DO $open_schema$ BEGIN\n  IF (SELECT last_value NOT BETWEEN {min} AND {max} FROM {name}) THEN\n    {alter} RESTART WITH {start};\n  ELSE\n    {alter};\n  END IF;\nEND $open_schema$");
    let step = st(sql, &key(q, Part::Object { object: "sequence".into() }));
    Some(destructive(step, &crate::tr!("Se il valore attuale è fuori dai nuovi limiti, la sequenza riparte da {start}", "If the current value is outside the new bounds, the sequence restarts at {start}"), None))
}

/// Whether `name` is in `text` as a whole name, not as a part of a longer one.
pub(super) fn mentions(text: &str, name: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '"' || c == '.';
    text.match_indices(name).any(|(i, _)| !text[..i].ends_with(part) && !text[i + name.len()..].starts_with(|c: char| c != '.' && part(c)))
}

/// Whether a column of this type uses the type `q`, also as an array.
fn is_of_type(data_type: &str, q: &QName) -> bool {
    let base = data_type.trim_end_matches("[]");
    base == quote_qname(q) || (q.schema == "public" && base == quote_ident(&q.name))
}

/// Whether it is an enum of the schema, or an array of one.
fn is_enum(s: &Schema, data_type: &str) -> bool {
    s.opaque.iter().any(|o| o.kind == "type" && o.name.as_ref().is_some_and(|q| is_of_type(data_type, q)) && labels(&[o]).is_some())
}

/// Whether something that stays in place uses the type `q`, so it cannot be dropped.
fn type_in_use(s: &Schema, q: &QName, stale: &BTreeSet<(String, QName)>) -> bool {
    let name = quote_qname(q);
    let in_tables = s.tables.values().any(|t| {
        t.columns.iter().any(|c| is_of_type(&c.data_type, q) || c.default.as_ref().is_some_and(|d| mentions(d, &name)))
            || t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::Check { expr } if mentions(expr, &name)))
    });
    // Views that change are dropped before the type.
    let in_objects = s.opaque.iter().any(|o| {
        let own = o.kind == "type" && o.name.as_ref() == Some(q);
        let goes = o.kind == "view" && o.name.as_ref().is_some_and(|n| stale.contains(&(o.kind.clone(), n.clone())));
        o.kind != "grant" && !own && !goes && mentions(&o.sql, &name)
    });
    in_tables || in_objects
}

/// What one item creates, changes or removes, as far as other items can depend on it.
pub(super) enum Thing {
    Relation(QName),
    Type(QName),
    Column(QName, String),
    Function(QName),
}

impl Thing {
    fn name(&self) -> String {
        match self {
            Thing::Relation(q) | Thing::Function(q) | Thing::Type(q) => object_name(q),
            Thing::Column(q, c) => format!("{}.{c}", object_name(q)),
        }
    }
}

/// The relations and column names a statement reads.
#[derive(Default)]
pub(super) struct Refs {
    pub(super) relations: BTreeSet<QName>,
    pub(super) columns: BTreeSet<String>,
    /// `*`: any column of them.
    star: bool,
    /// Referenced by a foreign key that does not name the columns: any column of these.
    whole: BTreeSet<QName>,
}

impl Refs {
    pub(super) fn add(&mut self, sql: &str) {
        fn strings<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a str>) {
            match v {
                serde_json::Value::Object(m) => {
                    out.extend(m.get("sval").and_then(|s| s.as_str()));
                    m.values().for_each(|v| strings(v, out));
                }
                serde_json::Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
                _ => {}
            }
        }
        fn walk(v: &serde_json::Value, r: &mut Refs) {
            match v {
                serde_json::Value::Object(m) => {
                    if m.get("defname").and_then(|d| d.as_str()) == Some("owned_by") {
                        let mut names = vec![];
                        m.values().for_each(|v| strings(v, &mut names));
                        if let [.., table, column] = names[..] {
                            let schema = if names.len() > 2 { names[names.len() - 3] } else { "public" };
                            r.relations.insert(QName::new(schema, table));
                            r.columns.insert(column.to_string());
                        }
                    }
                    r.star |= m.contains_key("AStar");
                    if let Some(t) = m.get("pktable").filter(|_| m.get("pk_attrs").and_then(|a| a.as_array()).is_some_and(Vec::is_empty))
                        && let Some(name) = t.get("relname").and_then(|n| n.as_str())
                    {
                        let schema = t.get("schemaname").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).unwrap_or("public");
                        r.whole.insert(QName::new(schema, name));
                    }
                    for (k, v) in m {
                        if matches!(k.as_str(), "ColumnRef" | "keys" | "including" | "fk_attrs" | "pk_attrs" | "columns" | "using_clause") {
                            let mut names = vec![];
                            strings(v, &mut names);
                            r.columns.extend(names.into_iter().map(String::from));
                        }
                        if matches!(k.as_str(), "IndexElem" | "StatsElem") {
                            r.columns.extend(v.get("name").and_then(|n| n.as_str()).map(String::from));
                        }
                        walk(v, r);
                    }
                }
                serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, r)),
                _ => {}
            }
        }
        self.relations.extend(relations(sql));
        if let Ok(r) = pg_query::parse(sql, 0) {
            walk(&serde_json::to_value(&r.protobuf).unwrap_or_default(), self);
        }
    }

    pub(super) fn uses(&self, t: &Thing) -> bool {
        match t {
            Thing::Relation(q) => self.relations.contains(q),
            Thing::Column(q, c) => self.whole.contains(q) || (self.relations.contains(q) && (self.star || self.columns.contains(c))),
            Thing::Function(_) | Thing::Type(_) => false,
        }
    }
}

/// The items that make something `b` has and `a` lacks, or has in another form: a table, a column
/// (new, or of another type), a view. With `routines`, also the functions and types that differ.
fn differing(a: &Schema, b: &Schema, routines: bool) -> BTreeMap<String, Thing> {
    let mut out = BTreeMap::new();
    for (q, t) in &b.tables {
        let Some(old) = a.tables.get(q) else {
            out.insert(key(q, Part::Table).id(), Thing::Relation(q.clone()));
            continue;
        };
        for c in &t.columns {
            if old.columns.iter().find(|x| x.name == c.name).is_none_or(|x| x.data_type != c.data_type) {
                out.insert(key(q, Part::Column { name: c.name.clone() }).id(), Thing::Column(q.clone(), c.name.clone()));
            }
        }
    }
    let (ga, gb) = (groups(a), groups(b));
    for ((kind, q), v) in &gb {
        if ga.get(&(kind.clone(), q.clone())).map(|x| norm_set(x)) == Some(norm_set(v)) {
            continue;
        }
        let thing = match kind.as_str() {
            "view" => Thing::Relation(q.clone()),
            "function" if routines => Thing::Function(q.clone()),
            "type" if routines => Thing::Type(q.clone()),
            _ => continue,
        };
        out.insert(key(q, Part::Object { object: kind.clone() }).id(), thing);
    }
    out
}

/// What `from` has and `to` removes or replaces, by the item that does it.
fn taken_away(from: &Schema, to: &Schema) -> BTreeMap<String, Thing> {
    let mut out = differing(to, from, true);
    // A view or a function that is only new in `to` takes nothing away; one that is gone does.
    let (ga, gb) = (groups(from), groups(to));
    out.retain(|_, t| match t {
        Thing::Relation(q) => from.tables.contains_key(q) || ga.contains_key(&("view".to_string(), q.clone())),
        Thing::Function(q) => ga.contains_key(&("function".to_string(), q.clone())) && !gb.contains_key(&("function".to_string(), q.clone())),
        Thing::Column(..) => true,
        Thing::Type(_) => false,
    });
    out
}

/// The text of the parameter defaults that use `value` of the enum `q`: a body is not checked when
/// the function is created, a default is evaluated.
fn default_uses(sql: &str, q: &QName, value: &str) -> bool {
    let Some(NodeEnum::CreateFunctionStmt(f)) = pg_query::parse(sql, 0).ok().and_then(|r| r.protobuf.stmts.first()?.stmt.clone()?.node) else { return false };
    let of_enum = |t: &TypeName| signature_type(t).is_some_and(|t| is_of_type(t.trim_start_matches("setof "), q));
    f.parameters.iter().any(|p| {
        let Some(NodeEnum::FunctionParameter(p)) = &p.node else { return false };
        let Some(default) = p.defexpr.as_ref().and_then(|d| d.node.as_ref()) else { return false };
        let text = serde_json::to_string(default).unwrap_or_default();
        let has = |word: &str| text.contains(&format!("\"sval\":{}", serde_json::Value::from(word)));
        has(value) && (p.arg_type.as_ref().is_some_and(of_enum) || has(&q.name))
    })
}

fn still_used(q: &QName) -> String {
    crate::tr!("{} la usa ancora: applicala dopo", "{} still uses it: apply it afterwards", object_name(q))
}

/// The definitions the table keeps while the items of `wait` do: all of them when it is the table.
fn old_texts(t: &Table, wait: &BTreeMap<String, String>) -> Vec<String> {
    let waits = |p: Part| wait.contains_key(&key(&t.name, p).id());
    let whole = waits(Part::Table);
    let columns = t.columns.iter().filter(|c| whole || waits(Part::Column { name: c.name.clone() })).map(column_line);
    let constraints = t.constraints.iter().filter(|c| whole || waits(Part::Constraint { name: c.name.clone() })).map(constraint_line);
    let indexes = t.indexes.iter().filter(|i| whole || waits(Part::Index { name: i.name.clone() })).map(|i| i.definition.clone());
    columns.chain(constraints).chain(indexes).collect()
}

/// The constraints and indexes of the table that make these columns unique: a foreign key needs one.
fn unique_parts(t: &Table, columns: &[String]) -> Vec<Part> {
    let wanted: BTreeSet<&String> = columns.iter().collect();
    let same = |c: &[String]| c.iter().collect::<BTreeSet<_>>() == wanted;
    let constraints = t.constraints.iter().filter(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } if same(columns))).map(|c| Part::Constraint { name: c.name.clone() });
    let indexes = t.indexes.iter().filter(|i| i.unique && same(&i.columns)).map(|i| Part::Index { name: i.name.clone() });
    constraints.chain(indexes).collect()
}

/// Postgres refuses to use an enum value in the transaction that adds it: the changes that do are
/// left out, to be applied after it, and so are those that depend on them. `values` are the new
/// ones, `true` for those of an enum left to the user, which the plan does not add. `dropped`
/// are the objects the plan drops. Returns the enums with a value that something waits for.
fn wait_for_values(ph: &mut Phases, from: &Schema, to: &Schema, values: &[(QName, String, bool)], dropped: &BTreeSet<(String, QName)>, excluded: &mut Vec<(String, String)>) -> BTreeSet<QName> {
    let mut wait: BTreeMap<String, String> = BTreeMap::new();
    let mut enums = BTreeSet::new();
    let steps: Vec<(&String, &str)> = [&ph.early_objects, &ph.drop_parts, &ph.create_tables, &ph.alter_columns, &ph.add_constraints, &ph.indexes, &ph.fks, &ph.late_objects, &ph.drop_columns, &ph.drop_tables, &ph.drop_early_objects, &ph.drop_objects, &ph.props, &ph.outside]
        .into_iter()
        .flatten()
        .filter_map(|s| s.item.as_ref().map(|i| (i, s.sql.as_str())))
        .collect();
    let refs: Vec<Refs> = steps.iter().map(|(_, sql)| {
        let mut r = Refs::default();
        r.add(sql);
        r
    }).collect();
    for (q, value, left_out) in values {
        let tables: Vec<&Table> = to.tables.values().filter(|t| t.columns.iter().any(|c| is_of_type(&c.data_type, q))).collect();
        // A column of another type may well hold the same text.
        let others: BTreeSet<String> = tables.iter().flat_map(|t| t.columns.iter().filter(|c| !is_of_type(&c.data_type, q)).map(|c| key(&t.name, Part::Column { name: c.name.clone() }).id())).collect();
        // The relations that show the enum: its tables and the views that read them, at any depth.
        let mut carriers: BTreeSet<QName> = tables.iter().map(|t| t.name.clone()).collect();
        let name = quote_qname(q);
        let bare = quote_ident(&q.name);
        // Partitioned and other tables kept as text too.
        carriers.extend(to.opaque.iter().filter(|o| o.kind == "table" && (mentions(&o.sql, &name) || (q.schema == "public" && mentions(&o.sql, &bare)))).filter_map(|o| o.name.clone()));
        loop {
            let more: Vec<QName> = to.opaque.iter().filter(|o| o.kind == "view").filter_map(|o| o.name.as_ref().filter(|n| !carriers.contains(*n) && !relations(&o.sql).is_disjoint(&carriers)).cloned()).collect();
            if more.is_empty() {
                break;
            }
            carriers.extend(more);
        }
        let text = literal(value);
        for ((item, sql), r) in steps.iter().zip(&refs) {
            // The statements that add the value are not uses of it.
            if !sql.contains(&text) || sql.starts_with("ALTER TYPE ") {
                continue;
            }
            let uses = if item.starts_with("function:") {
                default_uses(sql, q, value)
            } else {
                mentions(sql, &name) || (!others.contains(*item) && !r.relations.is_disjoint(&carriers))
            };
            if uses {
                enums.insert(q.clone());
                let why = if *left_out {
                    crate::tr!("Dipende da {}, che va applicata dopo: applicala dopo", "It depends on {}, which has to wait: apply it afterwards", object_name(q))
                } else {
                    crate::tr!("Usa il valore {} appena aggiunto all'enum {}: applicala dopo", "It uses the value {} just added to the enum {}: apply it afterwards", literal(value), object_name(q))
                };
                wait.insert((*item).clone(), why);
            }
        }
    }
    if wait.is_empty() {
        return enums;
    }
    // Follow the chain until nothing else depends on what waits.
    let made = differing(from, to, true);
    let mut gone = taken_away(from, to);
    // Also what is dropped to be created again: a function with a new signature, a rebuilt view.
    for (kind, q) in dropped {
        let thing = match kind.as_str() {
            "view" => Thing::Relation(q.clone()),
            "function" => Thing::Function(q.clone()),
            _ => continue,
        };
        gone.insert(key(q, Part::Object { object: kind.clone() }).id(), thing);
    }
    let old = groups(from);
    // Types, functions and sequences that go away, for the columns that keep their old definition.
    let new = groups(to);
    let leaving: Vec<(String, &(String, QName))> = old.keys().filter(|kq| matches!(kq.0.as_str(), "type" | "function" | "sequence") && (!new.contains_key(*kq) || dropped.contains(*kq))).map(|kq| (key(&kq.1, Part::Object { object: kq.0.clone() }).id(), kq)).collect();
    loop {
        let mut more: BTreeMap<String, String> = BTreeMap::new();
        for (item, what) in wait.keys().filter_map(|i| made.get(i).map(|t| (i, t))) {
            for ((other, sql), r) in steps.iter().zip(&refs) {
                let used = match what {
                    Thing::Function(f) => calls(sql, f),
                    Thing::Type(t) => mentions(sql, &quote_qname(t)) || (t.schema == "public" && mentions(sql, &quote_ident(&t.name))),
                    _ => r.uses(what),
                };
                if *other != item && !wait.contains_key(*other) && used {
                    more.entry((*other).clone()).or_insert_with(|| crate::tr!("Dipende da {}, che va applicata dopo: applicala dopo", "It depends on {}, which has to wait: apply it afterwards", what.name()));
                }
            }
        }
        // A view or a trigger that waits keeps its old definition, and what that one reads stays.
        for ((kind, q), stmts) in &old {
            let item = key(q, Part::Object { object: kind.clone() }).id();
            if !matches!(kind.as_str(), "view" | "trigger") || !wait.contains_key(&item) {
                continue;
            }
            let mut r = Refs::default();
            stmts.iter().for_each(|o| r.add(&o.sql));
            for (other, what) in &gone {
                let used = match what {
                    Thing::Function(f) => stmts.iter().any(|o| calls(&o.sql, f)),
                    _ => r.uses(what),
                };
                if used && !wait.contains_key(other) && steps.iter().any(|(i, _)| *i == other) {
                    more.entry(other.clone()).or_insert_with(|| still_used(q));
                }
            }
        }
        // So does what waits in a table, or a table that is not dropped yet.
        for (q, t) in &from.tables {
            let kept = old_texts(t, &wait);
            if kept.is_empty() {
                continue;
            }
            for (other, (kind, name)) in leaving.iter().filter(|(i, _)| !wait.contains_key(i) && steps.iter().any(|(s, _)| *s == i)) {
                let used = |sql: &String| match kind.as_str() {
                    "function" => calls(sql, name),
                    _ => mentions(sql, &quote_qname(name)) || (name.schema == "public" && mentions(sql, &quote_ident(&name.name))),
                };
                if kept.iter().any(used) {
                    more.entry(other.clone()).or_insert_with(|| still_used(q));
                }
            }
        }
        // A foreign key that stays keeps the table it points at, with its key and columns.
        for (q, t) in &from.tables {
            for f in &t.foreign_keys {
                let stays = wait.contains_key(&key(q, Part::ForeignKey { name: f.name.clone() }).id()) || wait.contains_key(&key(q, Part::Table).id());
                let other = key(&f.ref_table, Part::Table).id();
                let mut needed = vec![];
                if gone.contains_key(&other) {
                    needed.push(other);
                }
                if let (Some(target), Some(after)) = (from.tables.get(&f.ref_table), to.tables.get(&f.ref_table)) {
                    let removed = f.ref_columns.iter().filter(|c| !after.columns.iter().any(|x| x.name == **c)).map(|c| Part::Column { name: c.clone() });
                    needed.extend(unique_parts(target, &f.ref_columns).into_iter().chain(removed).map(|p| key(&f.ref_table, p).id()));
                }
                for other in needed.into_iter().filter(|i| stays && !wait.contains_key(i) && steps.iter().any(|(s, _)| *s == i)) {
                    more.entry(other).or_insert_with(|| still_used(q));
                }
            }
        }
        if more.is_empty() {
            break;
        }
        wait.extend(more);
    }
    for phase in [&mut ph.drop_fks, &mut ph.drop_objects, &mut ph.drop_parts, &mut ph.create_tables, &mut ph.alter_columns, &mut ph.add_constraints, &mut ph.indexes, &mut ph.fks, &mut ph.late_objects, &mut ph.drop_columns, &mut ph.drop_tables, &mut ph.drop_early_objects, &mut ph.props, &mut ph.validate, &mut ph.outside] {
        phase.retain(|s| !s.item.as_ref().is_some_and(|i| wait.contains_key(i)));
    }
    let waits = |s: &Step| s.item.as_ref().is_some_and(|i| wait.contains_key(i));
    // A rename and a schema a new table needs are run all the same: they belong to no item, or the
    // baseline would record the waiting change as applied.
    ph.early_objects.retain(|s| !waits(s) || s.sql.starts_with("CREATE SCHEMA IF NOT EXISTS"));
    for s in ph.renames.iter_mut().chain(&mut ph.early_objects) {
        if waits(s) {
            s.item = None;
        }
    }
    excluded.extend(wait);
    enums
}

/// The names of the tables, with their indexes and keys, and of the objects kept as text that share theirs.
fn relation_names(s: &Schema) -> BTreeSet<QName> {
    let keys = |t: &Table| t.constraints.iter().filter(|c| !matches!(c.kind, ConstraintKind::Check { .. })).map(|c| c.name.clone()).collect::<Vec<_>>();
    let of_table = |t: &Table| t.indexes.iter().map(|i| i.name.clone()).chain(keys(t)).map(|n| QName::new(&t.name.schema, n)).chain([t.name.clone()]).collect::<Vec<_>>();
    let objects = s.opaque.iter().filter(|o| matches!(o.kind.as_str(), "view" | "sequence" | "type" | "table" | "table-part"));
    s.tables.values().flat_map(of_table).chain(objects.flat_map(|o| super::order::relations_made(&o.sql))).collect()
}

/// What goes away and cannot leave its name in time to the one that takes it, with the name it gets until then,
/// and the statements that give it.
fn put_aside(from: &Schema, cur: &Schema, to: &Schema, renames: &Renames, taken: &BTreeSet<QName>) -> (BTreeMap<QName, QName>, Vec<Step>) {
    let (ga, gb) = (groups(cur), groups(to));
    let renamed: BTreeSet<&QName> = renames.tables.iter().filter(|(old, _)| from.tables.contains_key(old)).map(|(_, new)| new).collect();
    let mut used: BTreeSet<QName> = relation_names(cur).union(taken).cloned().collect();
    let (mut out, mut steps) = (BTreeMap::new(), vec![]);
    let mut aside = |what: &str, q: &QName, item: ItemKey| {
        let base: String = q.name.char_indices().take_while(|(i, c)| i + c.len_utf8() <= 55).map(|(_, c)| c).collect();
        let Some(free) = (1..).map(|i| QName::new(&q.schema, format!("{base}_old{}", if i == 1 { String::new() } else { i.to_string() }))).find(|n| !used.contains(n)) else { return };
        steps.push(st(format!("ALTER {what} {} RENAME TO {}", quote_qname(q), quote_ident(&free.name)), &item));
        used.insert(free.clone());
        out.insert(q.clone(), free);
    };
    for (kq, stmts) in ga.iter().filter(|(kq, _)| taken.contains(&kq.1) && !gb.contains_key(*kq)) {
        let (kind, q) = kq;
        let names = |sql: &str| super::order::names_relation(sql, q);
        let in_defaults = || cur.tables.values().flat_map(|t| &t.columns).any(|c| c.default.as_ref().is_some_and(|d| names(&format!("SELECT {d}"))));
        let in_bodies = || cur.opaque.iter().any(|o| o.kind == "function" && names(&o.sql));
        let in_use = match kind.as_str() {
            "type" => type_in_use(cur, q, &ga.keys().filter(|kq| !gb.contains_key(*kq)).cloned().collect()),
            "sequence" => in_defaults() || in_bodies(),
            _ => false,
        };
        let what = match kind.as_str() {
            "type" => "TYPE",
            "sequence" => "SEQUENCE",
            "table" => "TABLE",
            "view" if stmts.iter().any(|o| o.sql.trim_start().to_uppercase().starts_with("CREATE MATERIALIZED VIEW")) => "MATERIALIZED VIEW",
            "view" => "VIEW",
            _ => continue,
        };
        if in_use || renamed.contains(q) {
            aside(what, q, key(q, Part::Object { object: kind.clone() }));
        }
    }
    // An index, or the one of a key, that has the new name of a table.
    for (old, t) in &from.tables {
        let now = renames.tables.iter().find(|(o, _)| o == old).map_or(old, |(_, new)| new);
        let keys = t.constraints.iter().filter(|c| !matches!(c.kind, ConstraintKind::Check { .. })).map(|c| (&c.name, Part::Constraint { name: c.name.clone() }));
        for (name, part) in keys.chain(t.indexes.iter().map(|i| (&i.name, Part::Index { name: i.name.clone() }))) {
            let q = QName::new(&t.name.schema, name);
            if renamed.contains(&q) {
                let part = if to.tables.contains_key(now) { part } else { Part::Table };
                aside("INDEX", &q, key(now, part));
            }
        }
    }
    // The sequence that a `serial` or an identity made, when the column goes or stops being one.
    for (old, t) in &from.tables {
        let now = renames.tables.iter().find(|(o, _)| o == old).map_or(old, |(_, new)| new);
        for c in &t.columns {
            let name = renames.columns.iter().find(|(t, o, _)| t == now && *o == c.name).map_or(&c.name, |(_, _, new)| new);
            let made = |c: &Column| c.identity.is_some() || serial::base(&c.data_type).is_some();
            let stays = to.tables.get(now).is_some_and(|t| t.columns.iter().any(|x| x.name == *name && made(x)));
            let q = serial::sequence_name(old, &c.name);
            if made(c) && !stays && taken.contains(&q) && !gb.contains_key(&("sequence".to_string(), q.clone())) {
                let part = if to.tables.contains_key(now) { Part::Column { name: name.clone() } } else { Part::Table };
                aside("SEQUENCE IF EXISTS", &q, key(now, part));
            }
        }
    }
    // A table whose rows are the type of a column that changes.
    for q in cur.tables.keys().filter(|q| taken.contains(*q) && !to.tables.contains_key(*q) && !becomes_text(cur, to, q)) {
        if cur.tables.values().any(|t| t.name != *q && t.columns.iter().any(|c| is_of_type(&c.data_type, q))) {
            aside("TABLE", q, key(q, Part::Table));
        }
    }
    (out, steps)
}

/// The columns of the keys and of the unique indexes that change or go away, and whether it is the primary key:
/// a foreign key that points at them has to be dropped before and added after.
fn changed_keys<'a>(a: &'a Table, b: &Table) -> Vec<(&'a Vec<String>, bool)> {
    let keys = a.constraints.iter().filter(|c| !b.constraints.contains(c)).filter_map(|c| match &c.kind {
        ConstraintKind::PrimaryKey { columns } => Some((columns, true)),
        ConstraintKind::Unique { columns, .. } => Some((columns, false)),
        ConstraintKind::Check { .. } => None,
    });
    keys.chain(a.indexes.iter().filter(|i| i.unique && !b.indexes.contains(i)).map(|i| (&i.columns, false))).collect()
}

/// A foreign key may name the columns of a key in another order.
fn same_columns(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|c| b.contains(c))
}

/// The foreign keys of the tables kept as text that point at these columns of `q`, with their table and their name.
fn text_keys<'a>(s: &'a Schema, q: &QName, columns: &[String], pk: bool) -> Vec<(&'a Opaque, QName, String)> {
    let points = |o: &&Opaque| {
        let refs = refs_of(&[*o]);
        (pk && refs.whole.contains(q)) || columns.iter().all(|c| refs.columns.contains(c))
    };
    let parts = s.opaque.iter().filter(|o| matches!(o.kind.as_str(), "table" | "table-part"));
    parts.filter_map(|o| super::order::foreign_key(&o.sql).filter(|(_, _, other)| other == q).map(|(table, name, _)| (o, table, name))).filter(|(o, ..)| points(o)).collect()
}

/// The table without the indexes and the checks that call a function on its rows: the function needs the table.
fn without_row_calls(s: &Schema, t: &Table) -> Table {
    let takes = |o: &&Opaque| o.kind == "function" && o.sql.contains(&t.name.name) && super::order::names_type(&o.sql, &t.name);
    let functions: Vec<&QName> = if t.indexes.is_empty() && t.constraints.is_empty() { vec![] } else { s.opaque.iter().filter(takes).filter_map(|o| o.name.as_ref()).collect() };
    let mut t = t.clone();
    t.indexes.retain(|i| !functions.iter().any(|f| calls(&i.definition, f)));
    t.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::Check { expr } if functions.iter().any(|f| calls(&format!("SELECT {expr}"), f))));
    t
}

/// Whether the table is in the model in `from` and only text in `to`.
fn becomes_text(from: &Schema, to: &Schema, q: &QName) -> bool {
    from.tables.contains_key(q) && !to.tables.contains_key(q) && to.opaque.iter().any(|o| o.kind == "table" && o.name.as_ref() == Some(q))
}

/// The statements of each object kept as text, by kind and name.
type Groups<'a> = BTreeMap<(String, QName), Vec<&'a Opaque>>;

fn groups(s: &Schema) -> Groups<'_> {
    let mut m = Groups::new();
    for o in &s.opaque {
        if let Some(n) = &o.name {
            let kind = if o.kind == "table-part" { "table" } else { o.kind.as_str() };
            m.entry((kind.to_string(), n.clone())).or_default().push(o);
        }
    }
    m
}

fn norm_set(v: &[&Opaque]) -> BTreeSet<String> {
    v.iter().map(|o| normalize_stmt(&o.sql)).collect()
}

/// An object kept as text, with the statements that remove it (and whether each is destructive).
type Drop = ((String, QName), Vec<(String, bool)>);

const EARLY: [&str; 5] = ["extension", "schema", "type", "sequence", "function"];

#[derive(Default)]
struct Phases {
    renames: Vec<Step>,
    drop_fks: Vec<Step>,
    drop_objects: Vec<Step>,
    drop_parts: Vec<Step>,
    early_objects: Vec<Step>,
    create_tables: Vec<Step>,
    alter_columns: Vec<Step>,
    add_constraints: Vec<Step>,
    indexes: Vec<Step>,
    fks: Vec<Step>,
    late_objects: Vec<Step>,
    drop_columns: Vec<Step>,
    drop_tables: Vec<Step>,
    drop_early_objects: Vec<Step>,
    props: Vec<Step>,
    validate: Vec<Step>,
    outside: Vec<Step>,
}

/// Whether nothing at all in `s` uses the type `q`, also by its bare name.
fn type_unused(s: &Schema, q: &QName) -> bool {
    let bare = quote_ident(&q.name);
    let named = q.schema == "public"
        && s.opaque.iter().any(|o| o.kind != "grant" && !(o.kind == "type" && o.name.as_ref() == Some(q)) && mentions(&o.sql, &bare));
    !named && !type_in_use(s, q, &BTreeSet::new())
}

/// Whether the type of the column is altered. A `serial` is an integer.
fn retypes(a: &Column, b: &Column) -> bool {
    let of = |c: &Column| serial::base(&c.data_type).map_or_else(|| c.data_type.clone(), String::from);
    of(a) != of(b) || a.collation != b.collation
}

/// Whether a foreign key can join columns of these types: PostgreSQL has an operator between them.
fn joins(a: &str, b: &str) -> bool {
    let of = |t: &str| match type_parts(serial::base(t).unwrap_or(t)).0 {
        "smallint" | "integer" | "bigint" => "integer".to_string(),
        "varchar" | "text" => "text".to_string(),
        "numeric" => "numeric".to_string(),
        _ => t.to_string(),
    };
    of(a) == of(b)
}

/// The column of the foreign key that changes type, when the key could not stand between that change
/// and the one of the column on the other side.
fn parted_types(from: &Schema, to: &Schema, q: &QName, f: &ForeignKey) -> Option<ItemKey> {
    let table = from.tables.get(&f.ref_table)?;
    let primary = || table.constraints.iter().find_map(|c| if let ConstraintKind::PrimaryKey { columns } = &c.kind { Some(columns) } else { None });
    let pointed = if f.ref_columns.is_empty() { primary()? } else { &f.ref_columns };
    let types = |t: &QName, c: &String| {
        let of = |s: &Schema| s.tables.get(t)?.columns.iter().find(|x| x.name == *c).map(|x| x.data_type.clone());
        Some((of(from)?, of(to)?))
    };
    f.columns.iter().zip(pointed).find_map(|(c, r)| {
        let ((c0, c1), (r0, r1)) = (types(q, c)?, types(&f.ref_table, r)?);
        let changed = if c0 != c1 { Some((q, c)) } else if r0 != r1 { Some((&f.ref_table, r)) } else { None };
        changed.filter(|_| !joins(&c0, &r1) || !joins(&c1, &r0)).map(|(t, c)| key(t, Part::Column { name: c.clone() }))
    })
}

/// The columns dropped and added again, with the one whose change asks for it: those that
/// [`regenerates`] says, and the generated ones that read a column of another type.
fn created_again(a: &Table, b: &Table, sets: bool) -> BTreeMap<String, String> {
    let pairs: Vec<(&Column, &Column)> = a.columns.iter().filter_map(|c| Some((c, b.columns.iter().find(|x| x.name == c.name)?))).collect();
    let mut out = BTreeMap::new();
    for (c, x) in &pairs {
        let read = c.generated.as_ref().filter(|_| x.generated.is_some()).and_then(|g| pairs.iter().find(|(y, z)| retypes(y, z) && y.name != c.name && expr_uses_column(&g.expr, &y.name)));
        if regenerates(c, x, sets) {
            out.insert(c.name.clone(), c.name.clone());
        } else if let Some((y, _)) = read {
            out.insert(c.name.clone(), y.name.clone());
        }
    }
    out
}

/// A function whose body PostgreSQL reads when it is created (`BEGIN ATOMIC`), and then keeps from
/// changes to what it names.
fn is_atomic(stmts: &[&Opaque]) -> bool {
    stmts.iter().any(|o| reads_body(&o.sql))
}

pub(super) fn reads_body(sql: &str) -> bool {
    let stmts = pg_query::parse(sql, 0).map(|r| r.protobuf.stmts).unwrap_or_default();
    stmts.iter().any(|s| matches!(s.stmt.as_ref().and_then(|s| s.node.as_ref()), Some(NodeEnum::CreateFunctionStmt(f)) if f.sql_body.is_some()))
}

fn refs_of(stmts: &[&Opaque]) -> Refs {
    let mut r = Refs::default();
    stmts.iter().for_each(|o| r.add(&o.sql));
    r
}

/// The objects kept as text of the database, and the ones that each names.
struct Named<'a> {
    objects: Vec<&'a (String, QName)>,
    named_by: BTreeMap<usize, BTreeSet<usize>>,
}

impl<'a> Named<'a> {
    fn new(g: &'a Groups) -> Self {
        let texts: Vec<Vec<&str>> = g.iter().map(|((k, _), v)| v.iter().filter(|o| k == "trigger" || stmt_rank(&o.sql) == 0).map(|o| o.sql.as_str()).collect()).collect();
        Self { objects: g.keys().collect(), named_by: super::order::named_by(&texts) }
    }

    /// The functions that cannot be dropped, because something that stays in place depends on them, with the views
    /// and functions they need. `from`: only those functions.
    fn kept(&self, s: &Schema, stale: &BTreeSet<(String, QName)>, from: &dyn Fn(&QName) -> bool) -> BTreeSet<(String, QName)> {
        let droppable = |i: &usize| matches!(self.objects[*i].0.as_str(), "view" | "function");
        let mut out: BTreeSet<usize> = (0..self.objects.len()).filter(|i| self.objects[*i].0 == "function" && from(&self.objects[*i].1) && function_in_use(s, &self.objects[*i].1, stale)).collect();
        loop {
            let more: Vec<usize> = out.iter().flat_map(|i| &self.named_by[i]).copied().filter(|j| droppable(j) && !out.contains(j)).collect();
            if more.is_empty() {
                return out.into_iter().map(|i| self.objects[i].clone()).collect();
            }
            out.extend(more);
        }
    }

    /// Adds the views, the functions and the triggers that need one of the views and functions in `gone`.
    fn add_users(&self, gone: &mut BTreeSet<(String, QName)>) {
        loop {
            let user = |i: &usize| {
                let (kind, q) = self.objects[*i];
                // The triggers of a view go with it.
                let needs = |j: &usize| matches!(self.objects[*j].0.as_str(), "view" | "function") && gone.contains(self.objects[*j]) && !(kind == "trigger" && *q == self.objects[*j].1);
                matches!(kind.as_str(), "view" | "function" | "trigger") && !gone.contains(self.objects[*i]) && self.named_by[i].iter().any(needs)
            };
            let more: Vec<(String, QName)> = (0..self.objects.len()).filter(user).map(|i| self.objects[i].clone()).collect();
            if more.is_empty() {
                return;
            }
            gone.extend(more);
        }
    }
}

/// The triggers and the functions of [`is_atomic`] that use one of the columns.
fn others_reading(columns: &[Thing], g: &Groups) -> BTreeSet<(String, QName)> {
    let uses = |v: &[&Opaque]| {
        let r = refs_of(v);
        columns.iter().any(|c| r.uses(c))
    };
    g.iter().filter(|((k, _), v)| !columns.is_empty() && (k == "trigger" || (k == "function" && is_atomic(v))) && uses(v)).map(|(kq, _)| kq.clone()).collect()
}

/// The columns of `from` that are altered in a way Postgres refuses while a view reads them: another
/// type or collation, or created again. A view still names a renamed table or column as it was.
fn retyped_columns(from: &Schema, to: &Schema, renames: &Renames, sets: bool) -> Vec<Thing> {
    let mut out = vec![];
    for (q, a) in &from.tables {
        let Some(b) = to.tables.get(q) else { continue };
        let again = created_again(a, b, sets);
        for c in &a.columns {
            if again.contains_key(&c.name) || b.columns.iter().any(|x| x.name == c.name && retypes(c, x)) {
                let table = renames.tables.iter().find(|(_, new)| new == q).map(|(old, _)| old);
                let column = renames.columns.iter().find(|(t, _, new)| t == q && *new == c.name).map(|(_, old, _)| old);
                for t in std::iter::once(q).chain(table) {
                    out.extend(std::iter::once(&c.name).chain(column).map(|c| Thing::Column(t.clone(), c.clone())));
                }
            }
        }
    }
    out
}

/// [`super::Language::held_columns`]: the columns that go away while a policy uses them, or change while a
/// function that cannot be dropped, which PostgreSQL refuses.
pub(super) fn held_columns(from: &Schema, to: &Schema, renames: &Renames, version: Option<&str>) -> Vec<(QName, String, String)> {
    let mut out = vec![];
    let mut cur = from.clone();
    renames.tables.iter().filter(|(old, _)| from.tables.contains_key(old)).for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    renames.columns.iter().for_each(|(q, old, new)| rename_column_in(&mut cur, q, old, new));
    let (ga, gb) = (groups(from), groups(to));
    let names = Named::new(&ga);
    let kept = names.kept(from, &BTreeSet::new(), &|_| true);
    let kept_after = names.kept(from, &BTreeSet::new(), &|q| gb.contains_key(&("function".to_string(), q.clone())));
    let remade = remade_functions(&ga, &gb);
    let readers: Vec<(&(String, QName), Refs)> = kept.iter().map(|kq| (kq, refs_of(&ga[kq]))).collect();
    for (q, a) in from.tables.iter().filter(|_| !readers.is_empty()) {
        let now = renames.tables.iter().find(|(old, _)| old == q).map_or(q, |(_, new)| new);
        let Some(b) = to.tables.get(now) else { continue };
        let again = cur.tables.get(now).map(|a| created_again(a, b, sets_expression(version))).unwrap_or_default();
        for c in &a.columns {
            let name = renames.columns.iter().find(|(t, old, _)| t == now && *old == c.name).map_or(&c.name, |(_, _, new)| new);
            let holds = |kq: &(String, QName)| match b.columns.iter().find(|x| x.name == *name) {
                Some(x) => retypes(c, x) || again.contains_key(name),
                // It goes at the end, when a function with another body does not read it any more.
                None => kept_after.contains(kq) && (kq.0 == "view" || remade.contains(&kq.1)),
            };
            if let Some((kq, _)) = readers.iter().find(|(kq, r)| r.uses(&Thing::Column(q.clone(), c.name.clone())) && holds(kq)) {
                let by = object_name(&kq.1);
                out.push((q.clone(), c.name.clone(), crate::tr!("{by} usa la colonna e non si può eliminare, perché altri oggetti dipendono da lei: applica la modifica a mano", "{by} uses the column and cannot be dropped, because other objects depend on it: apply the change by hand")));
            }
        }
    }
    out.extend(super::table_parts::held_columns(from, to, renames));
    out
}

/// [`super::Language::follow_types`]
pub(super) fn follow_types(from: &Schema, to: &mut Schema, project: &Schema, renames: &Renames, unchanged: &dyn Fn(&ItemKey) -> bool) {
    let mut cur = from.clone();
    renames.tables.iter().filter(|(old, _)| from.tables.contains_key(old)).for_each(|(old, new)| rename_table_in(&mut cur, old, new));
    renames.columns.iter().for_each(|(q, old, new)| rename_column_in(&mut cur, q, old, new));
    let mut read = vec![];
    for (q, t) in &mut to.tables {
        let Some((a, p)) = cur.tables.get(q).zip(project.tables.get(q)) else { continue };
        let names: Vec<String> = a.columns.iter().filter(|c| t.columns.iter().any(|x| x.name == c.name && !joins(&c.data_type, &x.data_type))).map(|c| c.name.clone()).collect();
        let same = |part: Part| unchanged(&key(q, part));
        for c in t.constraints.iter_mut().filter(|c| matches!(&c.kind, ConstraintKind::Check { expr } if names.iter().any(|n| expr_uses_column(expr, n)))) {
            if let Some(x) = p.constraints.iter().find(|x| x.name == c.name).filter(|_| same(Part::Constraint { name: c.name.clone() })) {
                *c = x.clone();
            }
        }
        for i in t.indexes.iter_mut().filter(|i| has_expression(&i.definition) && names.iter().any(|n| index_uses_column(&i.definition, n))) {
            if let Some(x) = p.indexes.iter().find(|x| x.name == i.name).filter(|_| same(Part::Index { name: i.name.clone() })) {
                *i = x.clone();
            }
        }
        for c in t.columns.iter_mut().filter(|c| c.generated.as_ref().is_some_and(|g| names.iter().any(|n| expr_uses_column(&g.expr, n)))) {
            if let Some(x) = p.columns.iter().find(|x| x.name == c.name).filter(|_| same(Part::Column { name: c.name.clone() })) {
                c.generated = x.generated.clone();
            }
        }
        read.extend(names.into_iter().map(|n| Thing::Column(q.clone(), n)));
    }
    if read.is_empty() {
        return;
    }
    super::table_parts::follow(&read, &cur, to, project, unchanged);
    let objects = groups(&cur);
    let users: Vec<(String, QName)> = views_reading(&read, &objects).into_iter().chain(others_reading(&read, &objects)).filter(|(k, q)| unchanged(&key(q, Part::Object { object: k.clone() }))).collect();
    // The owner and the comments stay as they are.
    let creates = |o: &Opaque| users.iter().any(|(k, q)| *k == o.kind && o.name.as_ref() == Some(q)) && (o.kind == "trigger" || stmt_rank(&o.sql) == 0);
    let new: Vec<Opaque> = project.opaque.iter().filter(|o| creates(o)).cloned().collect();
    to.opaque.retain(|o| !(creates(o) && new.iter().any(|n| (&n.kind, &n.name) == (&o.kind, &o.name))));
    to.opaque.extend(new);
}

/// The views that have to be dropped and created again around those column changes: the ones that
/// read such a column, and the ones that read them.
fn views_reading(columns: &[Thing], views: &BTreeMap<(String, QName), Vec<&Opaque>>) -> BTreeSet<(String, QName)> {
    let refs: Vec<(&(String, QName), Refs)> = views.iter().filter(|((k, _), _)| k == "view").map(|(kq, v)| {
        let mut r = Refs::default();
        v.iter().filter(|o| stmt_rank(&o.sql) == 0).for_each(|o| r.add(&o.sql));
        (kq, r)
    }).collect();
    let mut out: BTreeSet<(String, QName)> = refs.iter().filter(|(_, r)| columns.iter().any(|c| r.uses(c))).map(|(kq, _)| (*kq).clone()).collect();
    loop {
        let more: Vec<(String, QName)> = refs.iter().filter(|(kq, r)| !out.contains(*kq) && out.iter().any(|(_, q)| r.relations.contains(q))).map(|(kq, _)| (*kq).clone()).collect();
        if more.is_empty() {
            return out;
        }
        out.extend(more);
    }
}

/// Statements that bring `from` (the database, logical roles) to `to`; `roles` maps logical roles
/// to the database's. `renames` are done first, so data stays. `version`: see [`super::Language::migrate`].
pub fn migrate(from: &Schema, to: &Schema, renames: &Renames, o: &PlanOptions, version: Option<&str>, roles: &dyn Fn(&str) -> String) -> (Vec<Step>, Vec<(String, String)>) {
    let first = build(from, to, renames, o, version, roles, &BTreeSet::new());
    // An enum nothing uses can be dropped and created again: then nothing has to wait for it.
    let again: BTreeSet<QName> = first.waited.iter().filter(|q| type_unused(from, q)).cloned().collect();
    let built = if again.is_empty() { first } else { build(from, to, renames, o, version, roles, &again) };
    (built.steps, built.excluded)
}

struct Built {
    steps: Vec<Step>,
    excluded: Vec<(String, String)>,
    /// Enums with a new value that some change waits for.
    waited: BTreeSet<QName>,
}

/// [`migrate`], with the enums in `recreate` dropped and created again instead of altered.
fn build(from: &Schema, to: &Schema, renames: &Renames, o: &PlanOptions, version: Option<&str>, roles: &dyn Fn(&str) -> String, recreate: &BTreeSet<QName>) -> Built {
    let sets = sets_expression(version);
    let mut ph = Phases::default();
    let mut excluded = vec![];
    let mut cur = from.clone();
    for (old, new) in &renames.tables {
        if cur.tables.contains_key(old) {
            ph.renames.push(st(format!("ALTER TABLE {} RENAME TO {}", quote_qname(old), quote_ident(&new.name)), &key(new, Part::Table)));
            rename_table_in(&mut cur, old, new);
        }
    }
    for (q, old, new) in &renames.columns {
        if cur.tables.get(q).is_some_and(|t| t.columns.iter().any(|c| &c.name == old)) {
            ph.renames.push(st(format!("ALTER TABLE {} RENAME COLUMN {} TO {}", quote_qname(q), quote_ident(old), quote_ident(new)), &key(q, Part::Column { name: new.clone() })));
            rename_column_in(&mut cur, q, old, new);
        }
    }

    // A `serial` column of before that now names its sequence: the sequence is already there.
    for (q, a) in &from.tables {
        for c in a.columns.iter().filter(|c| serial::base(&c.data_type).is_some()) {
            let s = serial::sequence_name(q, &c.name);
            let of = |o: &&Opaque| (o.kind == "sequence" && o.name.as_ref() == Some(&s)) || owner_statement(o).is_some_and(|(x, _)| x == s);
            if !cur.opaque.iter().any(|o| of(&o)) {
                let base = serial::base(&c.data_type).unwrap_or_default();
                let made = |o: &Opaque| if o.name.is_some() { Opaque { sql: format!("CREATE SEQUENCE {} AS {base}", quote_qname(&s)), ..o.clone() } } else { o.clone() };
                cur.opaque.extend(to.opaque.iter().filter(of).filter(|o| o.name.is_none() || role_of(o).is_none()).map(made));
            }
        }
    }

    // The names that something of the target has: what goes away leaves them first.
    let taken = relation_names(to);
    let (aside, first) = put_aside(from, &cur, to, renames, &taken);
    ph.renames.splice(0..0, first);
    let now = |q: &QName| aside.get(q).unwrap_or(q).clone();

    // Foreign keys that must be dropped and added again because the key they point at changes, or a
    // column they use is created again; in that case with the item of the column.
    let mut rebuild: BTreeMap<(QName, String), Option<String>> = BTreeMap::new();
    for (q, a) in &cur.tables {
        let Some(b) = to.tables.get(q) else { continue };
        for (cols, pk) in changed_keys(a, b) {
            for (fq, ft) in &cur.tables {
                for f in ft.foreign_keys.iter().filter(|f| &f.ref_table == q && (same_columns(&f.ref_columns, cols) || (pk && f.ref_columns.is_empty()))) {
                    rebuild.insert((fq.clone(), f.name.clone()), None);
                }
            }
            // Also those of the tables kept as text, that stay as they are.
            for (o, table, name) in text_keys(&cur, q, cols, pk) {
                let step = |sql: String| Step { item: None, ..st(sql, &key(q, Part::Table)) };
                ph.drop_fks.push(step(format!("ALTER TABLE {} DROP CONSTRAINT {}", quote_qname(&table), quote_ident(&name))));
                if to.opaque.iter().any(|x| x.kind == "table" && x.name.as_ref() == Some(&table)) {
                    ph.fks.push(step(o.sql.clone()));
                }
            }
        }
    }

    for (q, a) in &cur.tables {
        for f in &a.foreign_keys {
            if let Some(k) = parted_types(&cur, to, q, f) {
                rebuild.entry((q.clone(), f.name.clone())).or_insert_with(|| Some(k.id()));
            }
        }
    }

    for (q, a) in &cur.tables {
        let Some(b) = to.tables.get(q) else { continue };
        create_again(&mut ph, &mut rebuild, &cur, a, b, sets);
    }

    // Schemas used by new tables that the database does not have yet.
    let have: BTreeSet<&str> = cur.tables.keys().map(|q| q.schema.as_str()).chain(cur.opaque.iter().filter(|x| x.kind == "schema").filter_map(|x| x.name.as_ref().map(|n| n.name.as_str()))).collect();
    let declared: BTreeSet<&str> = to.opaque.iter().filter(|x| x.kind == "schema").filter_map(|x| x.name.as_ref().map(|n| n.name.as_str())).collect();
    let mut new_schemas = BTreeSet::new();
    for q in to.tables.keys().filter(|q| !cur.tables.contains_key(*q) && !becomes_text(to, &cur, q)) {
        if q.schema != "public" && !have.contains(q.schema.as_str()) && !declared.contains(q.schema.as_str()) && new_schemas.insert(q.schema.clone()) {
            ph.early_objects.push(st(format!("CREATE SCHEMA IF NOT EXISTS {}", quote_ident(&q.schema)), &key(q, Part::Table)));
        }
    }

    for (q, b) in &to.tables {
        let qq = quote_qname(q);
        let Some(a) = cur.tables.get(q) else {
            if becomes_text(to, &cur, q) {
                excluded.push((key(q, Part::Table).id(), crate::tr!("Tabella non modellata {}: la modifica va applicata a mano", "Table {} is not modelled: apply the change by hand", object_name(q))));
                continue;
            }
            // New table: created whole, its foreign keys after every table exists.
            let k = key(q, Part::Table);
            let mut plain = b.clone();
            plain.foreign_keys.clear();
            ph.create_tables.push(st(create_statement(&plain).trim_end_matches(';').to_string(), &k));
            ph.add_constraints.extend(not_valid_statements(b).into_iter().map(|s| st(s, &k)));
            ph.indexes.extend(b.indexes.iter().map(|i| st(i.definition.clone(), &k)));
            ph.fks.extend(b.foreign_keys.iter().map(|f| st(fk_statement(q, f), &k)));
            comments(&mut ph.props, None, b, &k);
            if let Some(ow) = &b.owner {
                ph.props.push(st(format!("ALTER TABLE {qq} OWNER TO {}", quote_ident(&roles(ow))), &k));
            }
            continue;
        };
        // A generated column that reads another keeps it as it is: it goes before.
        let again = created_again(a, b, sets);
        for (c, by) in again.iter().filter(|(c, by)| c != by) {
            ph.alter_columns.push(st(format!("ALTER TABLE {qq} DROP COLUMN {}", quote_ident(c)), &key(q, Part::Column { name: by.clone() })));
        }
        // A generated column may read any of the others: it goes after them.
        let (generated, plain): (Vec<&Column>, Vec<&Column>) = b.columns.iter().partition(|c| c.generated.is_some());
        for c in plain.into_iter().chain(generated) {
            let k = key(q, Part::Column { name: c.name.clone() });
            let qc = quote_ident(&c.name);
            let Some(old) = a.columns.iter().find(|x| x.name == c.name) else {
                let mut s = st(format!("ALTER TABLE {qq} ADD COLUMN {}", new_column_line(c)), &k);
                ph.add_constraints.extend(column_not_valid(q, c).map(|s| st(s, &k)));
                if c.not_null && c.default.is_none() && c.identity.is_none() && c.generated.is_none() {
                    s.impact = count(format!("SELECT count(*) FROM {qq}"), crate::lang::pick("Colonna NOT NULL senza default: fallirà se la tabella ha righe ({n})", "NOT NULL column without a default: it fails if the table has rows ({n})"));
                }
                ph.alter_columns.push(s);
                if let Some(cm) = c.comment.as_ref().filter(|x| !x.is_empty()) {
                    ph.props.push(st(format!("COMMENT ON COLUMN {qq}.{qc} IS {}", literal(cm)), &k));
                }
                continue;
            };
            let by = again.get(&c.name);
            // Its values are computed again: nothing is lost.
            let k = if let Some(by) = by.filter(|by| **by != c.name) {
                let k = key(q, Part::Column { name: by.clone() });
                ph.alter_columns.push(st(format!("ALTER TABLE {qq} ADD COLUMN {}", new_column_line(c)), &k));
                ph.add_constraints.extend(column_not_valid(q, c).map(|s| st(s, &k)));
                k
            } else {
                let enums = is_enum(&cur, &old.data_type) && is_enum(to, &c.data_type);
                let first = ph.alter_columns.len();
                alter_serial(&mut ph.alter_columns, &cur, to, q, old, c, enums, sets, &k);
                if by.is_none() {
                    name_not_null(&mut ph.alter_columns, first, q, old, c, major(version).is_some_and(|m| m >= 18), &k);
                }
                match (column_not_valid(q, old), column_not_valid(q, c)) {
                    (None, Some(s)) => ph.add_constraints.push(st(s, &k)),
                    (Some(_), None) if !c.not_null => ph.alter_columns.push(st(format!("ALTER TABLE {qq} ALTER COLUMN {qc} DROP NOT NULL"), &k)),
                    _ => {}
                }
                k
            };
            // A column created again has no comment yet.
            if old.comment != c.comment || (by.is_some() && c.comment.as_ref().is_some_and(|x| !x.is_empty())) {
                let v = c.comment.as_ref().filter(|x| !x.is_empty()).map(|x| literal(x)).unwrap_or_else(|| "NULL".into());
                ph.props.push(st(format!("COMMENT ON COLUMN {qq}.{qc} IS {v}"), &k));
            }
        }
        // Here too a generated column goes before the ones it reads.
        let mut gone: Vec<&Column> = a.columns.iter().filter(|c| !b.columns.iter().any(|x| x.name == c.name)).collect();
        gone.sort_by_key(|c| c.generated.is_none());
        for c in gone {
            let k = key(q, Part::Column { name: c.name.clone() });
            let qc = quote_ident(&c.name);
            let s = st(format!("ALTER TABLE {qq} DROP COLUMN {qc}"), &k);
            ph.drop_columns.push(destructive(s, crate::lang::pick("Elimina la colonna e i suoi dati", "Drops the column and its data"), count(format!("SELECT count(*) FROM {qq} WHERE {qc} IS NOT NULL"), crate::lang::pick("Elimina i dati di {n} righe", "Deletes the data of {n} rows"))));
        }
        // Constraints (PK, UNIQUE, CHECK).
        for c in &a.constraints {
            let k = key(q, Part::Constraint { name: c.name.clone() });
            let s = st(format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&now(&QName::new(&q.schema, &c.name)).name)), &k);
            match b.constraints.iter().find(|x| x.name == c.name) {
                Some(x) if x == c => {}
                Some(_) => ph.drop_parts.push(s),
                None => ph.drop_parts.push(destructive(s, crate::lang::pick("Rimuove il vincolo", "Drops the constraint"), None)),
            }
        }
        for c in &b.constraints {
            let k = key(q, Part::Constraint { name: c.name.clone() });
            if a.constraints.iter().find(|x| x.name == c.name) == Some(c) {
                continue;
            }
            let check = matches!(c.kind, ConstraintKind::Check { .. });
            if check && o.not_valid && c.native_options.is_empty() {
                ph.add_constraints.push(st(format!("ALTER TABLE {qq} ADD {} NOT VALID", constraint_line(c)), &k));
                ph.validate.push(st(format!("ALTER TABLE {qq} VALIDATE CONSTRAINT {}", quote_ident(&c.name)), &k));
            } else {
                ph.add_constraints.push(st(format!("ALTER TABLE {qq} ADD {}", constraint_line(c)), &k));
            }
        }
        // Indexes.
        for i in &a.indexes {
            let s = st(format!("DROP INDEX {}", quote_qname(&now(&QName::new(&q.schema, &i.name)))), &key(q, Part::Index { name: i.name.clone() }));
            match b.indexes.iter().find(|x| x.name == i.name) {
                Some(x) if x == i => {}
                Some(_) => ph.drop_parts.push(s),
                None => ph.drop_parts.push(destructive(s, crate::lang::pick("Rimuove l'indice", "Drops the index"), None)),
            }
        }
        for i in &b.indexes {
            if a.indexes.iter().find(|x| x.name == i.name) == Some(i) {
                continue;
            }
            let k = key(q, Part::Index { name: i.name.clone() });
            // A foreign key added in the same plan needs it to be there, unless another key serves.
            let pointed = |(fq, t): (&QName, &Table)| {
                let old = cur.tables.get(fq);
                t.foreign_keys.iter().any(|f| &f.ref_table == q && same_columns(&f.ref_columns, &i.columns) && (rebuild.contains_key(&(fq.clone(), f.name.clone())) || old.is_none_or(|x| !x.foreign_keys.contains(f))))
            };
            let other_key = || b.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } if same_columns(columns, &i.columns)));
            let needed_now = i.unique && !other_key() && (to.tables.iter().any(pointed) || !text_keys(to, q, &i.columns, false).is_empty());
            if o.concurrently && !needed_now {
                let mut s = st(concurrently(&i.definition), &k);
                s.phase = Phase::After;
                ph.outside.push(s);
            } else {
                ph.indexes.push(st(i.definition.clone(), &k));
            }
        }
        // Foreign keys.
        for f in &a.foreign_keys {
            let s = st(format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&f.name)), &key(q, Part::ForeignKey { name: f.name.clone() }));
            match b.foreign_keys.iter().find(|x| x.name == f.name) {
                // Rebuilt only because the key it points at changes: not this item's change.
                Some(x) if x == f => {
                    if rebuild.contains_key(&(q.clone(), f.name.clone())) {
                        ph.drop_fks.push(Step { item: rebuild[&(q.clone(), f.name.clone())].clone(), ..s });
                    }
                }
                Some(_) => ph.drop_fks.push(s),
                None => ph.drop_fks.push(destructive(s, crate::lang::pick("Rimuove la chiave esterna", "Drops the foreign key"), None)),
            }
        }
        for f in &b.foreign_keys {
            let same = a.foreign_keys.iter().find(|x| x.name == f.name) == Some(f);
            if same && !rebuild.contains_key(&(q.clone(), f.name.clone())) {
                continue;
            }
            let k = key(q, Part::ForeignKey { name: f.name.clone() });
            if same {
                ph.fks.push(Step { item: rebuild[&(q.clone(), f.name.clone())].clone(), ..st(fk_statement(q, f), &k) });
            } else if o.not_valid && !f.not_valid {
                let fv = ForeignKey { not_valid: true, ..f.clone() };
                ph.fks.push(st(fk_statement(q, &fv), &k));
                ph.validate.push(st(format!("ALTER TABLE {qq} VALIDATE CONSTRAINT {}", quote_ident(&f.name)), &k));
            } else {
                ph.fks.push(st(fk_statement(q, f), &k));
            }
        }
        // Comment and owner (an owner the target does not state is not managed).
        let k = key(q, Part::Props);
        comments(&mut ph.props, Some(a), b, &k);
        if let Some(ow) = b.owner.as_ref().filter(|ow| a.owner.as_ref() != Some(*ow)) {
            ph.props.push(st(format!("ALTER TABLE {qq} OWNER TO {}", quote_ident(&roles(ow))), &k));
        }
    }
    // Tables whose name goes to an object of another kind: they leave it before that is created.
    let mut early_tables = vec![];
    for q in cur.tables.keys() {
        // One that becomes a table kept as text (partitioned, unlogged…) is left as it is.
        if to.tables.contains_key(q) || becomes_text(&cur, to, q) {
            continue;
        }
        let k = key(q, Part::Table);
        let qq = quote_qname(&now(q));
        // Foreign keys of other tables towards it go first.
        for (fq, ft) in &cur.tables {
            for f in ft.foreign_keys.iter().filter(|f| &f.ref_table == q && fq != q && to.tables.contains_key(fq)) {
                // Removed, changed and rebuilt ones are dropped above with their own table's changes.
                if !to.tables[fq].foreign_keys.contains(f) || rebuild.contains_key(&(fq.clone(), f.name.clone())) {
                    continue;
                }
                ph.drop_fks.push(Step { item: None, ..st(format!("ALTER TABLE {} DROP CONSTRAINT {}", quote_qname(fq), quote_ident(&f.name)), &key(fq, Part::ForeignKey { name: f.name.clone() })) });
            }
        }
        // Its own foreign keys too: dropped tables may point at each other.
        for f in &cur.tables[q].foreign_keys {
            ph.drop_fks.push(st(format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&f.name)), &k));
        }
        let early = taken.contains(q) && !aside.contains_key(q);
        // Its indexes and keys leave their names too.
        for name in relation_names(&Schema { tables: [(q.clone(), cur.tables[q].clone())].into(), ..Default::default() }).into_iter().filter(|n| n != q && !early && taken.contains(n) && !aside.contains_key(n)) {
            let index = cur.tables[q].indexes.iter().any(|i| i.name == name.name);
            ph.drop_parts.push(st(if index { format!("DROP INDEX {}", quote_qname(&name)) } else { format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&name.name)) }, &k));
        }
        // So do those that call a function that goes and takes the rows of the table: it needs the table.
        let (t, plain) = (&cur.tables[q], without_row_calls(&cur, &cur.tables[q]));
        for i in t.indexes.iter().filter(|i| !plain.indexes.contains(i)) {
            let name = QName::new(&q.schema, &i.name);
            // One whose name is taken is already dropped above.
            if early || !taken.contains(&name) || aside.contains_key(&name) {
                ph.drop_parts.push(st(format!("DROP INDEX {}", quote_qname(&now(&name))), &k));
            }
        }
        for c in t.constraints.iter().filter(|c| !plain.constraints.contains(c)) {
            ph.drop_parts.push(st(format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&c.name)), &k));
        }
        let into = if early { &mut early_tables } else { &mut ph.drop_tables };
        into.push(destructive(st(format!("DROP TABLE {qq}"), &k), crate::lang::pick("Elimina la tabella e tutti i suoi dati", "Drops the table and all its data"), count(format!("SELECT count(*) FROM {}", quote_qname(q)), crate::lang::pick("Elimina {n} righe", "Deletes {n} rows"))));
    }

    let (ga, gb) = (groups(&cur), groups(to));
    let retyped = retyped_columns(&cur, to, renames, sets);

    // Objects kept as text: changed ones are altered where Postgres can, else dropped and created again.
    let views_order = |g: &BTreeMap<(String, QName), Vec<&Opaque>>| -> Vec<QName> {
        let deps: BTreeMap<String, BTreeSet<String>> = g.iter().filter(|((k, _), _)| k == "view").map(|((_, q), v)| (q.to_string(), v.iter().flat_map(|o| view_deps(&o.sql)).filter(|d| *d != q.to_string()).collect())).collect();
        let order = topo(&deps).0;
        order.iter().filter_map(|n| g.keys().find(|(k, q)| k == "view" && q.to_string() == *n).map(|(_, q)| q.clone())).collect()
    };
    let mut stale: BTreeSet<(String, QName)> = ga.keys().chain(gb.keys()).filter(|kq| ga.get(*kq).map(|v| norm_set(v)) != gb.get(*kq).map(|v| norm_set(v))).cloned().collect();
    // What has to be dropped: the views that change, the functions that cannot be replaced, what reads a
    // column of another type. What needs one of them goes with it, and is created again.
    let names = Named::new(&ga);
    let of_functions = |v: BTreeSet<QName>| v.into_iter().map(|q| ("function".to_string(), q));
    let mut leaving: BTreeSet<(String, QName)> = stale.iter().filter(|kq| ga.contains_key(*kq) && (kq.0 == "view" || (kq.0 == "function" && !gb.contains_key(*kq)))).cloned().collect();
    leaving.extend(of_functions(remade_functions(&ga, &gb)).chain(views_reading(&retyped, &ga)).chain(others_reading(&retyped, &ga)));
    // Also what reads a table whose name goes to a view.
    let replaced: BTreeSet<QName> = gb.keys().filter(|(k, q)| k == "view" && cur.tables.contains_key(q)).map(|(_, q)| q.clone()).collect();
    let reads = |((k, _), v): &(&(String, QName), &Vec<&Opaque>)| {
        let whole = |o: &Opaque| (k == "view" || (k == "function" && is_atomic(v))) && !relations(&o.sql).is_disjoint(&replaced);
        // The rows of a table are a type too.
        let rows = |o: &Opaque| matches!(k.as_str(), "view" | "function") && replaced.iter().any(|q| super::order::names_type(&o.sql, q));
        !replaced.is_empty() && v.iter().any(|o| whole(o) || rows(o))
    };
    leaving.extend(ga.iter().filter(reads).map(|(kq, _)| kq.clone()));
    // Unless something in place depends on it: then it is left as it is.
    let kept = names.kept(&cur, &stale, &|q| gb.contains_key(&("function".to_string(), q.clone())));
    let held: BTreeSet<(String, QName)> = leaving.intersection(&kept).cloned().collect();
    leaving.retain(|kq| !kept.contains(kq));
    // A removed function that a table or a type calls goes last, and so does what it needs.
    let late = names.kept(&cur, &stale, &|_| true);
    let mut first: BTreeSet<(String, QName)> = leaving.iter().filter(|kq| gb.contains_key(*kq) || !late.contains(*kq)).cloned().collect();
    names.add_users(&mut first);
    leaving.extend(first);
    let remade: BTreeSet<QName> = leaving.iter().filter(|kq| kq.0 == "function" && gb.contains_key(*kq)).map(|(_, q)| q.clone()).collect();
    stale.extend(leaving);
    let changed = |kq: &(String, QName)| stale.contains(kq);
    let owners = (sequence_owners(&Postgres, &cur), sequence_owners(&Postgres, to));
    // Postgres drops with a column the sequences it owns: the ones that stay leave it first.
    let there = columns_of(to);
    for (q, column, k) in owned_sequences(from, &cur, to, renames, &owners.0) {
        let kq = ("sequence".to_string(), q.clone());
        if there.contains(&column) || !gb.contains_key(&kq) {
            continue;
        }
        let alter = |owner: &str| st(format!("ALTER SEQUENCE {} OWNED BY {owner}", quote_qname(&q)), &k);
        ph.drop_fks.push(alter("NONE"));
        // One that differs in Compare gets its new owner with its own change.
        if let Some(new) = owners.1.get(&q).filter(|c| there.contains(*c) && !changed(&kq)) {
            ph.late_objects.push(alter(new));
        }
    }
    let mut drops: Vec<Drop> = vec![];
    let mut manual: BTreeSet<(String, QName)> = BTreeSet::new();
    let mut recreated: BTreeSet<(String, QName)> = BTreeSet::new();
    let mut values: Vec<(QName, String, bool)> = vec![];
    for (kq, stmts) in ga.iter().filter(|(kq, _)| kq.0 != "grant" && changed(kq)) {
        // A table the model does not cover (partitioned, unlogged…) is never dropped to be changed.
        if kq.0 == "table" && (gb.contains_key(kq) || (to.tables.contains_key(&kq.1) && !aside.contains_key(&kq.1))) {
            manual.insert(kq.clone());
            excluded.push((key(&kq.1, Part::Object { object: kq.0.clone() }).id(), crate::tr!("Tabella non modellata {}: la modifica va applicata a mano", "Table {} is not modelled: apply the change by hand", object_name(&kq.1))));
            continue;
        }
        // Types and sequences in use cannot be dropped: they are altered where Postgres can.
        if let Some(new) = gb.get(kq).filter(|_| kq.0 == "sequence" || kq.0 == "type") {
            let k = key(&kq.1, Part::Object { object: kq.0.clone() });
            if kq.0 == "sequence" {
                let ((stmts, had), (new, role)) = (role_apart(stmts), role_apart(new));
                let both = sequence(&stmts, owners.0.get(&kq.1)).zip(sequence(&new, owners.1.get(&kq.1)));
                if let Some((a, b, options)) = both.and_then(|(a, b)| alter_sequence(&a, &b).map(|o| (a, b, o))) {
                    // The owning column may be a new one.
                    let owner = options.iter().any(|o| o.starts_with("OWNED BY"));
                    let into = if owner { &mut ph.late_objects } else { &mut ph.early_objects };
                    if !options.is_empty() {
                        let alter = format!("ALTER SEQUENCE {} {}", quote_qname(&kq.1), options.join(" "));
                        into.push(restart_outside(&kq.1, &a, &b, &alter).unwrap_or_else(|| st(alter, &k)));
                    }
                    // After the owner of the table: a sequence that a column owns takes it from there.
                    ph.props.extend(role.filter(|r| role_of(r) != had.and_then(role_of)).map(|r| st(r.sql.clone(), &k)));
                    manual.insert(kq.clone());
                    continue;
                }
            } else if let Some(statements) = add_values(&kq.1, stmts, new).filter(|_| !recreate.contains(&kq.1)) {
                for (sql, value) in statements {
                    ph.early_objects.push(st(sql, &k));
                    values.push((kq.1.clone(), value, false));
                }
                manual.insert(kq.clone());
                continue;
            } else if type_in_use(&cur, &kq.1, &stale) {
                if let (Some(old), Some(new)) = (labels(stmts), labels(new)) {
                    values.extend(new.into_iter().filter(|v| !old.contains(v)).map(|v| (kq.1.clone(), v, true)));
                }
                excluded.push((k.id(), crate::tr!("Tipo {}: la modifica richiede di eliminarlo e altri oggetti lo usano, va applicata a mano", "Type {}: the change needs to drop it and other objects use it, apply it by hand", object_name(&kq.1))));
                manual.insert(kq.clone());
                continue;
            }
        }
        if kq.0 == "view" && held.contains(kq) {
            manual.insert(kq.clone());
            excluded.push((key(&kq.1, Part::Object { object: kq.0.clone() }).id(), crate::tr!("Vista {}: la modifica richiede di eliminarla, ma la usa una funzione da cui dipendono altri oggetti: applicala a mano", "View {}: the change needs to drop it, and a function that other objects depend on uses it: apply it by hand", object_name(&kq.1))));
            continue;
        }
        if kq.0 == "function" && gb.contains_key(kq) {
            if !remade.contains(&kq.1) && !held.contains(kq) {
                continue;
            }
            if held.contains(kq) {
                manual.insert(kq.clone());
                excluded.push((key(&kq.1, Part::Object { object: kq.0.clone() }).id(), crate::tr!("Funzione {}: per cambiarla va eliminata e creata di nuovo, ma altri oggetti la usano: va ricreata a mano", "Function {}: the change needs to drop it and create it again, and other objects use it: create it again by hand", object_name(&kq.1))));
                continue;
            }
            // With other parameters it is another function: nothing of the old one was to be kept.
            if replaces_in_place(&kq.0, &gb[kq]) && drop_object(&kq.0, &kq.1, stmts) == drop_object(&kq.0, &kq.1, &gb[kq]) {
                recreated.insert(kq.clone());
            }
        }
        // The triggers of a view go with it, under the name it has then.
        match drop_object(&kq.0, &now(&kq.1), stmts) {
            Some(d) => drops.push((kq.clone(), d)),
            None => excluded.push((key(&kq.1, Part::Object { object: kq.0.clone() }).id(), crate::tr!("{} {}: va rimosso a mano", "{} {}: remove it by hand", kq.0, object_name(&kq.1)))),
        }
    }
    for q in cur.tables.keys().filter(|q| becomes_text(&cur, to, q)) {
        manual.insert(("table".to_string(), q.clone()));
        for part in [Part::Table, Part::Object { object: "table".into() }] {
            excluded.push((key(q, part).id(), crate::tr!("Tabella non modellata {}: la modifica va applicata a mano", "Table {} is not modelled: apply the change by hand", object_name(q))));
        }
    }
    let dropped: BTreeSet<(String, QName)> = drops.iter().map(|(kq, _)| kq.clone()).collect();
    // These views are dropped and created again: what goes with them has to be created again too.
    let again: BTreeSet<QName> = dropped.iter().filter(|kq| kq.0 == "view" && gb.contains_key(*kq)).map(|(_, q)| q.clone()).collect();
    // GRANTs, only for objects whose GRANTs the target states.
    for ((kind, q), stmts) in gb.iter().filter(|((k, _), _)| k == "grant") {
        let want = grants::privileges(&Postgres, stmts);
        let have = grants::privileges(&Postgres, ga.get(&(kind.clone(), q.clone())).map(Vec::as_slice).unwrap_or(&[]));
        let k = key(q, Part::Grants);
        let qq = quote_qname(q);
        let who = |r: &str| if r == grants::PUBLIC { r.to_string() } else { quote_ident(&roles(r)) };
        let roles_all: BTreeSet<&String> = want.keys().chain(have.keys()).collect();
        for r in roles_all {
            let (w, h) = (want.get(r).cloned().unwrap_or_default(), have.get(r).cloned().unwrap_or_default());
            // A view created again has none of its privileges yet. It may also wait and stay as it
            // is: what the Project removes is revoked from what the database has.
            let add: Vec<String> = if again.contains(q) { w.iter().cloned().collect() } else { w.difference(&h).cloned().collect() };
            let del: Vec<String> = h.difference(&w).cloned().collect();
            if !add.is_empty() {
                ph.props.push(st(format!("GRANT {} ON TABLE {qq} TO {}", add.join(", "), who(r)), &k));
            }
            if !del.is_empty() {
                ph.props.push(destructive(st(format!("REVOKE {} ON TABLE {qq} FROM {}", del.join(", "), who(r)), &k), crate::lang::pick("Toglie permessi", "Removes permissions"), None));
            }
        }
    }
    let vdrop = views_order(&ga);
    let rank = |k: &str| ["trigger", "view", "table", "function", "sequence", "type", "schema", "extension"].iter().position(|x| *x == k).unwrap_or(0);
    drops.sort_by_key(|((k, q), _)| (rank(k), if k == "view" { usize::MAX - vdrop.iter().position(|v| v == q).unwrap_or(0) } else { 0 }, q.clone()));
    // Among them, the ones that name another go first. A table takes its own sequences with it.
    let texts: Vec<Vec<&str>> = drops.iter().map(|(kq, _)| ga[kq].iter().filter(|o| kq.0 != "sequence" || stmt_rank(&o.sql) == 0).map(|o| o.sql.as_str()).collect()).collect();
    let order = super::order::removal(&texts);
    let removed = |kq: &(String, QName)| !gb.contains_key(kq);
    // Removed types, sequences, schemas and extensions go last; recreated ones before their creation.
    // A removed function goes last when tables or types call it: they stop only after their own changes.
    let goes_last = |(kind, q): &(String, QName)| EARLY.contains(&kind.as_str()) && !(matches!(kind.as_str(), "sequence" | "type") && taken.contains(q) && !aside.contains_key(q)) && (kind != "function" || called_by_tables(&cur, q) || cur.opaque.iter().any(|o| o.kind == "type" && calls(&o.sql, q)));
    let mut last: BTreeSet<usize> = (0..drops.len()).filter(|i| removed(&drops[*i].0) && goes_last(&drops[*i].0)).collect();
    // So does what it names.
    let named_by = super::order::named_by(&texts);
    loop {
        let more: Vec<usize> = last.iter().flat_map(|i| &named_by[i]).copied().filter(|j| !last.contains(j) && removed(&drops[*j].0)).collect();
        if more.is_empty() {
            break;
        }
        last.extend(more);
    }
    // Tables kept as text that point at each other lose the foreign key first.
    for (n, i) in order.iter().enumerate() {
        for (table, name, other) in texts[*i].iter().filter_map(|s| super::order::foreign_key(s)) {
            if order[..n].iter().any(|j| drops[*j].0 == ("table".to_string(), other.clone())) {
                ph.drop_fks.push(st(format!("ALTER TABLE {} DROP CONSTRAINT {}", quote_qname(&table), quote_ident(&name)), &key(&table, Part::Object { object: "table".into() })));
            }
        }
    }
    // The owner and the privileges of the functions that are created again: PostgreSQL forgets them.
    let mut known = super::language::Domains::new();
    known.columns = super::calls::columns(to);
    let signature = |o: &Opaque| super::calls::signature(&o.sql, &known);
    let mut kept: BTreeSet<QName> = BTreeSet::new();
    if !cur.function_rights.is_empty() {
        for (kq, _) in drops.iter().filter(|((k, _), _)| k == "function") {
            let q = &kq.1;
            let new: Vec<(String, &Opaque)> = gb.get(kq).into_iter().flatten().filter_map(|o| Some((signature(o)?, *o))).collect();
            for (n, o) in &new {
                let sql = cur.function_rights.get(n).zip(drop_object("function", q, &[*o])).map(|(r, drop)| give_back(r, &drop));
                ph.props.extend(sql.into_iter().flatten().map(|s| st(s, &key(q, Part::Object { object: "function".into() }))));
            }
            // With one that does not come back, as another overload, something is lost.
            let back = |o: &Opaque| signature(o).is_some_and(|x| cur.function_rights.contains_key(&x) && new.iter().any(|(n, _)| *n == x));
            if cur.opaque.iter().filter(|o| o.kind == "function" && o.name.as_ref() == Some(q) && stmt_rank(&o.sql) == 0).all(back) {
                kept.insert(q.clone());
            }
        }
    }
    for (kq, _) in drops.iter().filter(|(kq, _)| kq.0 == "type" && gb.contains_key(kq)) {
        if let Some(owner) = cur.type_owners.get(&kq.1) {
            ph.props.push(st(format!("ALTER TYPE {} OWNER TO {}", quote_qname(&kq.1), quote_ident(owner)), &key(&kq.1, Part::Object { object: "type".into() })));
        }
    }
    // The texts of what goes last, by its item, for the order among them.
    let mut last_texts: BTreeMap<String, Vec<String>> = cur.tables.values().map(|t| (without_row_calls(&cur, t), key(&t.name, Part::Table).id())).map(|(t, id)| (id, std::iter::once(create_statement(&t)).chain(t.indexes.iter().map(|i| i.definition.clone())).collect())).collect();
    for i in order {
        let ((kind, q), d) = drops[i].clone();
        let k = key(&q, Part::Object { object: kind.clone() });
        let (removed, last) = (removed(&drops[i].0), last.contains(&i));
        if last {
            last_texts.insert(k.id(), texts[i].iter().map(|s| s.to_string()).collect());
        }
        let into = if last { &mut ph.drop_early_objects } else { &mut ph.drop_objects };
        // Postgres drops a sequence with the column that owns it.
        let owner = if kind == "sequence" && removed { sequence(&role_apart(&ga[&(kind.clone(), q.clone())]).0, owners.0.get(&q)).and_then(|s| s.owned_by) } else { None };
        let with_column = owner.is_some_and(|o| !columns_of(to).contains(&o));
        for (sql, destr) in d {
            let s = st(if with_column { sql.replacen("DROP SEQUENCE ", "DROP SEQUENCE IF EXISTS ", 1) } else { sql }, &k);
            into.push(if kind == "function" && kept.contains(&q) {
                Step { note: Some(crate::lang::pick("La funzione viene eliminata e creata di nuovo, con gli stessi permessi e proprietario", "The function is dropped and created again, with the same privileges and owner").into()), ..s }
            } else if recreated.contains(&(kind.clone(), q.clone())) {
                destructive(s, crate::lang::pick("La funzione viene eliminata e creata di nuovo: perde i permessi e il proprietario", "The function is dropped and created again: it loses its privileges and owner"), None)
            } else if destr || removed {
                destructive(s, crate::lang::pick("Elimina l'oggetto", "Drops the object"), None)
            } else {
                s
            });
        }
    }
    ph.drop_objects.extend(early_tables);
    let vcreate = views_order(&gb);
    // The triggers of a view go with it: those that do not change are created again too.
    let restored: BTreeSet<QName> = gb.keys().filter(|(k, q)| k == "trigger" && again.contains(q) && !changed(&(k.clone(), q.clone()))).map(|(_, q)| q.clone()).collect();
    let mut creates: Vec<(&(String, QName), &Vec<&Opaque>)> = gb.iter().filter(|(kq, _)| kq.0 != "grant" && !manual.contains(*kq) && (changed(kq) || dropped.contains(*kq) || (kq.0 == "trigger" && restored.contains(&kq.1)))).collect();
    let crank = |k: &str| ["extension", "schema", "type", "sequence", "function", "table", "view", "trigger"].iter().position(|x| *x == k).unwrap_or(8);
    creates.sort_by_key(|((k, q), _)| (crank(k), if k == "view" { vcreate.iter().position(|v| v == q).unwrap_or(0) } else { 0 }, q.clone()));
    for ((kind, q), stmts) in creates {
        let k = key(q, Part::Object { object: kind.clone() });
        let mut v: Vec<&&Opaque> = stmts.iter().collect();
        v.sort_by_key(|o| stmt_rank(&o.sql));
        // PostgreSQL gives a sequence to a column only when both have the same owner, which a table gets last.
        if kind == "sequence"
            && let (rest, Some(role)) = role_apart(stmts)
            && sequence(&rest, owners.1.get(q)).is_some_and(|s| s.owned_by.is_some())
        {
            v.retain(|o| role_of(o).is_none());
            ph.props.push(st(role.sql.clone(), &k));
        }
        // The column that owns a new sequence may be new too.
        if let [Some((create, owner))] = v.iter().map(|o| owner_apart(o)).collect::<Vec<_>>().as_slice() {
            ph.early_objects.push(st(create.clone(), &k));
            ph.late_objects.push(st(owner.clone(), &k));
            continue;
        }
        let into = if EARLY.contains(&kind.as_str()) { &mut ph.early_objects } else { &mut ph.late_objects };
        let replaced = kind == "function" && ga.contains_key(&(kind.clone(), q.clone())) && !dropped.contains(&(kind.clone(), q.clone()));
        into.extend(v.into_iter().map(|o| st(if replaced { replacing(&o.sql) } else { o.sql.clone() }, &k)));
    }

    // What the model does not have (`ENABLE ROW LEVEL SECURITY`, a policy…) comes with a new table.
    for o in to.opaque.iter().filter(|o| o.name.is_none()) {
        let about = facts::about_tables(&o.sql);
        let has = |s: &Schema, g: &Groups, q: &QName| s.tables.contains_key(q) || g.contains_key(&("table".to_string(), q.clone()));
        let Some(q) = about.iter().find(|q| !has(&cur, &ga, q)) else { continue };
        let part = if to.tables.contains_key(q) { Part::Table } else { Part::Object { object: "table".into() } };
        // A partition is attached when both tables are there.
        if about.iter().all(|q| has(to, &gb, q)) {
            ph.late_objects.push(st(o.sql.clone(), &key(q, part)));
        }
    }

    let waited = wait_for_values(&mut ph, &cur, to, &values, &dropped, &mut excluded);
    // A view that waits is not dropped, so it still has its triggers.
    for q in restored.iter().filter(|q| excluded.iter().any(|(i, _)| *i == key(q, Part::Object { object: "view".into() }).id())) {
        let item = Some(key(q, Part::Object { object: "trigger".into() }).id());
        ph.late_objects.retain(|s| s.item != item);
    }

    let mut steps = vec![];
    let Phases { renames, drop_fks, drop_objects, drop_parts, early_objects, create_tables, alter_columns, add_constraints, indexes, fks, late_objects, drop_columns, drop_tables, drop_early_objects, props, validate, outside } = ph;
    // What is made or changed goes after what it names: a function after the view that its body reads.
    let mut made: Vec<Step> = [early_objects, create_tables, alter_columns, add_constraints, indexes, fks, late_objects].into_iter().flatten().collect();
    let apart = super::order::without_circles(&made.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>());
    made = made.into_iter().enumerate().flat_map(|(i, s)| match apart.get(&i) {
        Some(parts) => parts.iter().map(|sql| Step { sql: sql.clone(), ..s.clone() }).collect(),
        None => vec![s],
    }).collect();
    let order = super::order::creation(&made.iter().map(|s| s.sql.as_str()).collect::<Vec<_>>());
    made = order.into_iter().map(|i| made[i].clone()).collect();
    // What goes away goes before what it names.
    let mut gone: Vec<Step> = drop_tables.into_iter().chain(drop_early_objects).collect();
    let order = super::order::removal(&gone.iter().map(|s| s.item.as_ref().and_then(|i| last_texts.get(i)).into_iter().flatten().map(String::as_str).collect()).collect::<Vec<_>>());
    gone = order.into_iter().map(|i| gone[i].clone()).collect();
    for p in [renames, drop_fks, drop_objects, drop_parts, made, drop_columns, gone, props, validate, outside] {
        steps.extend(p);
    }
    if !steps.is_empty() {
        steps.insert(0, Step { sql: "SET check_function_bodies = false;".into(), item: None, destructive: false, note: None, phase: Phase::Inside, restores: false, impact: None });
    }
    Built { steps, excluded, waited }
}

fn comments(out: &mut Vec<Step>, a: Option<&Table>, b: &Table, k: &ItemKey) {
    let qq = quote_qname(&b.name);
    let v = |c: &Option<String>| c.as_ref().filter(|x| !x.is_empty()).map(|x| literal(x));
    if v(&a.and_then(|a| a.comment.clone())) != v(&b.comment) && (a.is_some() || b.comment.is_some()) {
        out.push(st(format!("COMMENT ON TABLE {qq} IS {}", v(&b.comment).unwrap_or_else(|| "NULL".into())), k));
    }
    if a.is_none() {
        for c in &b.columns {
            if let Some(cm) = v(&c.comment) {
                out.push(st(format!("COMMENT ON COLUMN {qq}.{} IS {cm}", quote_ident(&c.name)), &ItemKey::new(b.name.clone(), Part::Table)));
            }
        }
    }
}

fn major(version: Option<&str>) -> Option<u32> {
    version?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The name of the `NOT NULL` of a column that is there; `from` is the first of its steps. Before 18, or when the
/// version is not known, a new one cannot have it.
fn name_not_null(steps: &mut Vec<Step>, from: usize, q: &QName, old: &Column, new: &Column, named: bool, k: &ItemKey) {
    let Some(name) = &new.not_null_name else { return };
    let (qq, qc) = (quote_qname(q), quote_ident(&new.name));
    let set = format!("ALTER TABLE {qq} ALTER COLUMN {qc} SET NOT NULL");
    if !has_not_null(old) && old.identity.is_none() {
        if let Some(s) = steps[from..].iter_mut().find(|s| named && s.sql.trim_end_matches(';') == set) {
            s.sql = st(format!("ALTER TABLE {qq} ADD CONSTRAINT {} NOT NULL {qc}", quote_ident(name)), k).sql;
        }
    } else if let Some(was) = old.not_null_name.as_ref().filter(|was| *was != name && (new.not_null || !old.not_null)) {
        steps.push(st(format!("ALTER TABLE {qq} RENAME CONSTRAINT {} TO {}", quote_ident(was), quote_ident(name)), k));
    }
}

/// Whether the database has `SET EXPRESSION`, which came with version 17. When the version is not known
/// (`None`) the answer is no: what does without it works on every version.
fn sets_expression(version: Option<&str>) -> bool {
    major(version).is_some_and(|m| m >= 17)
}

/// A generated column added to an existing one, STORED ↔ VIRTUAL, or another expression where the
/// database does not have `SET EXPRESSION` (`sets` false): Postgres cannot alter it, the column is
/// dropped and added again.
fn regenerates(a: &Column, b: &Column, sets: bool) -> bool {
    match (&a.generated, &b.generated) {
        (None, Some(_)) => true,
        (Some(x), Some(y)) => x.stored != y.stored || (!sets && x.expr != y.expr),
        _ => false,
    }
}

/// Whether the index has more than names of columns: an expression or a condition.
fn has_expression(definition: &str) -> bool {
    let Some(NodeEnum::IndexStmt(i)) = pg_query::parse(definition, 0).ok().and_then(|r| r.protobuf.stmts.first()?.stmt.clone()?.node) else { return false };
    i.where_clause.is_some() || i.index_params.iter().any(|p| matches!(&p.node, Some(NodeEnum::IndexElem(e)) if e.expr.is_some()))
}

/// Postgres drops with a column the indexes and constraints that use it, and refuses to drop it
/// while a foreign key points at it: for a column that is created again, those that stay as they are
/// get dropped before it and added after it.
fn create_again(ph: &mut Phases, rebuild: &mut BTreeMap<(QName, String), Option<String>>, cur: &Schema, a: &Table, b: &Table, sets: bool) {
    let q = &a.name;
    let qq = quote_qname(q);
    let columns = created_again(a, b, sets);
    // An expression keeps the type it was written for: where the new one does not compare, it is read again.
    let retyped = a.columns.iter().filter(|c| b.columns.iter().any(|x| x.name == c.name && !joins(&c.data_type, &x.data_type))).map(|c| (c.name.clone(), c.name.clone()));
    let compared: BTreeMap<String, String> = retyped.chain(columns.clone()).collect();
    if compared.is_empty() {
        return;
    }
    let first_compared = |uses: &dyn Fn(&str) -> bool| compared.iter().find(|(c, _)| uses(c)).map(|(_, by)| key(q, Part::Column { name: by.clone() }));
    let first = |uses: &dyn Fn(&str) -> bool| columns.iter().find(|(c, _)| uses(c)).map(|(_, by)| key(q, Part::Column { name: by.clone() }));
    // The column lists a foreign key can point at, among what is created again.
    let mut keys: Vec<(BTreeSet<&String>, ItemKey)> = vec![];
    let mut primary: &[String] = &[];
    for c in &a.constraints {
        let (cols, expr) = match &c.kind {
            ConstraintKind::PrimaryKey { columns } => {
                primary = columns;
                (Some(columns), None)
            }
            ConstraintKind::Unique { columns, .. } => (Some(columns), None),
            ConstraintKind::Check { expr } => (None, Some(expr)),
        };
        let k = first(&|col| cols.is_some_and(|x| x.iter().any(|y| y == col))).or_else(|| expr.and_then(|e| first_compared(&|col| expr_uses_column(e, col))));
        let Some(k) = k else { continue };
        if let Some(cols) = cols {
            keys.push((cols.iter().collect(), k.clone()));
        }
        // A changed or removed one is dropped, and added, with its own change.
        if b.constraints.contains(c) {
            ph.drop_parts.push(st(format!("ALTER TABLE {qq} DROP CONSTRAINT {}", quote_ident(&c.name)), &k));
            ph.add_constraints.push(st(format!("ALTER TABLE {qq} ADD {}", constraint_line(c)), &k));
        }
    }
    for i in &a.indexes {
        let reads = |col: &str| index_uses_column(&i.definition, col);
        let gone = first(&reads);
        let Some(k) = gone.clone().or_else(|| first_compared(&reads).filter(|_| has_expression(&i.definition))) else { continue };
        if i.unique && gone.is_some() {
            keys.push((i.columns.iter().collect(), k.clone()));
        }
        if b.indexes.contains(i) {
            ph.drop_parts.push(st(format!("DROP INDEX {}", quote_qname(&QName::new(&q.schema, &i.name))), &k));
            ph.indexes.push(st(i.definition.clone(), &k));
        }
    }
    for (fq, ft) in &cur.tables {
        for f in &ft.foreign_keys {
            let own = if fq == q { first(&|col| f.columns.iter().any(|x| x == col)) } else { None };
            let to: BTreeSet<&String> = if f.ref_columns.is_empty() { primary.iter().collect() } else { f.ref_columns.iter().collect() };
            let pointed = keys.iter().find(|(cols, _)| &f.ref_table == q && *cols == to).map(|(_, k)| k.clone());
            if let Some(k) = own.or(pointed) {
                rebuild.entry((fq.clone(), f.name.clone())).or_insert_with(|| Some(k.id()));
            }
        }
    }
}

/// `enums`: whether both types are enums, between which there is no cast. `sets`: as for [`regenerates`].
fn alter_column(out: &mut Vec<Step>, q: &QName, a: &Column, b: &Column, enums: bool, sets: bool, k: &ItemKey) {
    let pre = format!("ALTER TABLE {} ALTER COLUMN {}", quote_qname(q), quote_ident(&b.name));
    let qq = quote_qname(q);
    let qc = quote_ident(&b.name);
    if regenerates(a, b, sets) {
        let drop = st(format!("ALTER TABLE {qq} DROP COLUMN {qc}"), k);
        // Values that an expression gives are computed again: nothing is lost.
        let computed = a.generated.is_some() && a.generated.as_ref().map(|g| g.stored) == b.generated.as_ref().map(|g| g.stored);
        out.push(if computed { drop } else { destructive(drop, crate::lang::pick("La colonna viene ricreata: i valori attuali si perdono", "The column is created again: its current values are lost"), None) });
        out.push(st(format!("ALTER TABLE {qq} ADD COLUMN {}", new_column_line(b)), k));
        out.extend(column_not_valid(q, b).map(|s| st(s, k)));
        return;
    }
    // An identity column is NOT NULL whatever the text says.
    let nn = |c: &Column| c.not_null || c.identity.is_some();
    if a.identity.is_some() && b.identity.is_none() {
        out.push(st(format!("{pre} DROP IDENTITY"), k));
    }
    if a.generated.is_some() && b.generated.is_none() {
        out.push(st(format!("{pre} DROP EXPRESSION"), k));
    }
    // The old default may not cast to the new type: it goes first, and the new one is set after.
    let redefault = a.default.is_some() && a.generated.is_none() && !widening(&a.data_type, &b.data_type);
    if redefault {
        out.push(st(format!("{pre} DROP DEFAULT"), k));
    }
    if a.data_type != b.data_type || a.collation != b.collation {
        let coll = b.collation.as_ref().map(|c| format!(" COLLATE {c}")).unwrap_or_default();
        let using = if b.generated.is_some() { String::new() } else { format!(" USING {qc}{}::{}", if enums { "::text" } else { "" }, b.data_type) };
        let s = st(format!("{pre} TYPE {}{coll}{using}", b.data_type), k);
        if widening(&a.data_type, &b.data_type) {
            out.push(s);
        } else {
            let limit = char_limit(&b.data_type).filter(|n| char_limit(&a.data_type).is_none_or(|m| m > *n));
            let impact = limit.map(|n| Impact { sql: format!("SELECT count(*) FROM {qq} WHERE length({qc}::text) > {n}"), message: crate::tr!("{{n}} valori più lunghi di {n} caratteri", "{{n}} values longer than {n} characters") });
            out.push(destructive(s, &crate::tr!("{} → {}: possibile perdita di dati o errore di conversione", "{} → {}: possible data loss or conversion error", a.data_type, b.data_type), impact));
        }
    }
    let same_default = if a.data_type == b.data_type { default_text(a) == default_text(b) } else { a.default == b.default };
    if (redefault || !same_default) && b.identity.is_none() && b.generated.is_none() {
        match &b.default {
            Some(d) => out.push(st(format!("{pre} SET DEFAULT {d}"), k)),
            None if !redefault => out.push(st(format!("{pre} DROP DEFAULT"), k)),
            None => {}
        }
    }
    if nn(b) && !nn(a) {
        let mut s = st(format!("{pre} SET NOT NULL"), k);
        s.impact = count(format!("SELECT count(*) FROM {qq} WHERE {qc} IS NULL"), crate::lang::pick("{n} righe con NULL: il comando fallirà", "{n} rows with NULL: the statement will fail"));
        out.push(s);
    }
    match (a.identity, b.identity) {
        (None, Some(i)) => {
            // Postgres refuses an identity on a column that has a default.
            if a.default.is_some() && !redefault {
                out.push(st(format!("{pre} DROP DEFAULT"), k));
            }
            out.push(st(format!("{pre} ADD GENERATED {} AS IDENTITY", identity_word(i)), k));
            // The new values go after the ones that the column has.
            out.push(st(format!("SELECT setval(pg_get_serial_sequence({}, {}), (SELECT GREATEST(max({qc}), 0) + 1 FROM {qq}), false)", literal(&qq), literal(&b.name)), k));
        }
        (Some(x), Some(y)) if x != y => out.push(st(format!("{pre} SET GENERATED {}", identity_word(y)), k)),
        _ => {}
    }
    if let (Some(x), Some(y)) = (&a.generated, &b.generated)
        && x.expr != y.expr
    {
        out.push(st(format!("{pre} SET EXPRESSION AS ({})", y.expr), k));
    }
    if nn(a) && !nn(b) {
        out.push(st(format!("{pre} DROP NOT NULL"), k));
    }
}

/// [`alter_column`] for a column that is or becomes a `serial`, which only `CREATE` and `ADD COLUMN` understand.
#[allow(clippy::too_many_arguments)]
fn alter_serial(out: &mut Vec<Step>, cur: &Schema, to: &Schema, q: &QName, a: &Column, b: &Column, enums: bool, sets: bool, k: &ItemKey) {
    let (was, is) = (serial::expanded(q, a), serial::expanded(q, b));
    if was.is_none() == is.is_none() && a.data_type == b.data_type {
        return alter_column(out, q, a, b, enums, sets, k);
    }
    let old = was.as_ref().unwrap_or(a);
    let mut new = is.clone().unwrap_or_else(|| b.clone());
    let sequence = serial::sequence_name(q, &b.name);
    let create = is.is_some() && was.is_none();
    if create {
        // The default reads a sequence that does not exist yet.
        new.default = None;
    }
    // The default does not depend on which integer the column is.
    if was.is_some() && is.is_some() {
        let (x, y) = (Column { default: None, ..old.clone() }, Column { default: None, ..new.clone() });
        alter_column(out, q, &x, &y, enums, sets, k);
        // After a rename the sequence keeps its old name: the database is asked for it.
        let find = format!("pg_get_serial_sequence({}, {})", literal(&quote_qname(q)), literal(&b.name));
        out.push(st(format!("DO $$ BEGIN EXECUTE format('ALTER SEQUENCE %s AS {}', {find}); END $$", new.data_type), k));
        return;
    }
    // Its sequence goes with the default, before an identity makes another one, unless something else reads it.
    let mine = serial::sequence_name(q, &a.name);
    let reads = |c: &Column| c.default.as_ref().is_some_and(|d| super::order::names_relation(&format!("SELECT {d}"), &mine));
    let stays = to.opaque.iter().any(|o| o.name.as_ref() == Some(&mine) && o.kind == "sequence") || to.tables.values().flat_map(|t| &t.columns).any(reads);
    if was.is_some() && !stays {
        let find = format!("pg_get_serial_sequence({}, {})", literal(&quote_qname(q)), literal(&b.name));
        out.push(st(format!("ALTER TABLE {} ALTER COLUMN {} DROP DEFAULT", quote_qname(q), quote_ident(&b.name)), k));
        out.push(st(format!("DO $$ BEGIN EXECUTE 'DROP SEQUENCE ' || {find}; END $$"), k));
        alter_column(out, q, &Column { default: None, ..old.clone() }, &new, enums, sets, k);
    } else {
        alter_column(out, q, old, &new, enums, sets, k);
    }
    if create {
        let taken = |n: &QName| cur.opaque.iter().any(|o| o.kind == "sequence" && o.name.as_ref() == Some(n));
        let free = std::iter::once(sequence.clone()).chain((1..).map(|i| QName::new(&q.schema, format!("{}{i}", sequence.name)))).find(|n| !taken(n)).unwrap_or(sequence);
        let (s, qq, qc) = (quote_qname(&free), quote_qname(q), quote_ident(&b.name));
        out.push(st(format!("CREATE SEQUENCE {s} AS {}", new.data_type), k));
        out.push(st(format!("ALTER SEQUENCE {s} OWNED BY {qq}.{qc}"), k));
        out.push(st(format!("SELECT setval({}::regclass, (SELECT GREATEST(max({qc}), 0) + 1 FROM {qq}), false)", literal(&s)), k));
        out.push(st(format!("ALTER TABLE {qq} ALTER COLUMN {qc} SET DEFAULT {}", serial::default_of(&free)), k));
    }
}

fn identity_word(i: Identity) -> &'static str {
    match i {
        Identity::Always => "ALWAYS",
        Identity::ByDefault => "BY DEFAULT",
    }
}

/// The sequences that a column owns, with the column as `OWNED BY` names it after the renames and the item that
/// removes it.
fn owned_sequences(from: &Schema, cur: &Schema, to: &Schema, renames: &Renames, owners: &BTreeMap<QName, String>) -> Vec<(QName, String, ItemKey)> {
    let sequences: BTreeMap<QName, String> = groups(cur).iter().filter(|((k, _), _)| k == "sequence").filter_map(|((_, q), v)| Some((q.clone(), sequence(&role_apart(v).0, owners.get(q))?.owned_by?))).collect();
    let written = |q: &QName, c: &str| format!("{}.{}", quote_qname(q), quote_ident(c));
    let mut out = vec![];
    for (q, t) in &from.tables {
        let now = renames.tables.iter().find(|(old, _)| old == q).map_or(q, |(_, new)| new);
        for c in &t.columns {
            let name = renames.columns.iter().find(|(t, old, _)| t == now && *old == c.name).map_or(&c.name, |(_, _, new)| new);
            let k = key(now, if to.tables.contains_key(now) { Part::Column { name: name.clone() } } else { Part::Table });
            let serial = serial::base(&c.data_type).map(|_| serial::sequence_name(q, &c.name));
            let own = sequences.keys().filter(|s| sequences[*s] == written(q, &c.name)).chain(serial.iter().filter(|s| !sequences.contains_key(*s)));
            out.extend(own.map(|s| (s.clone(), written(now, name), k.clone())));
        }
    }
    out
}

/// Every column as an `OWNED BY` names it.
fn columns_of(s: &Schema) -> BTreeSet<String> {
    s.tables.values().flat_map(|t| t.columns.iter().map(|c| format!("{}.{}", quote_qname(&t.name), quote_ident(&c.name)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_expression_needs_a_known_version_from_17() {
        for (version, has) in [(Some("18.1"), true), (Some("17.0 (Debian 17.0-1)"), true), (Some("17beta1"), true), (Some("16.4"), false), (Some("9.6.24"), false), (Some(""), false), (Some("x"), false), (None, false)] {
            assert_eq!(sets_expression(version), has, "{version:?}");
        }
    }
}
