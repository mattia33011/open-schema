//! What lint asks of PostgreSQL: its types, and what a statement kept as text names.

use super::language::{TextFacts, TypeIssue, UserTypes};
use super::pg;
use crate::model::*;
use pg_query::protobuf::{AlterTableType, Node, ObjectType};
use pg_query::{DeparseOptions, NodeEnum};
use std::collections::BTreeSet;

/// The index without its `TABLESPACE`, and that.
pub(super) fn index_place(definition: &str) -> Option<(String, String)> {
    let node = pg_query::parse(definition, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node?;
    let NodeEnum::IndexStmt(mut i) = node else { return None };
    let place = std::mem::take(&mut i.table_space);
    let without = NodeEnum::IndexStmt(i).deparse(DeparseOptions::default()).ok()?;
    (!place.is_empty()).then(|| (without, format!("TABLESPACE {}", pg::quote_ident(&place))))
}

/// The tables that a statement without a name is about: a part of one that the model does not have, or a
/// partition and the table it is attached to.
pub(super) fn about_tables(sql: &str) -> Vec<QName> {
    let Some(node) = pg_query::parse(sql, 0).ok().and_then(|r| r.protobuf.stmts.first()?.stmt.clone()?.node) else { return vec![] };
    if let NodeEnum::AlterTableStmt(a) = &node
        && let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice()
        && let Some(NodeEnum::PartitionCmd(p)) = c.def.as_ref().and_then(|d| d.node.as_ref())
    {
        // `DETACH` says nothing of a new table.
        let attaches = a.objtype == ObjectType::ObjectTable as i32 && c.subtype == AlterTableType::AtAttachPartition as i32;
        return p.name.iter().chain(&a.relation).filter(|_| attaches).map(pg::qname).collect();
    }
    about_table(node).into_iter().collect()
}

fn about_table(node: NodeEnum) -> Option<QName> {
    let relation = match node {
        NodeEnum::AlterTableStmt(a) if a.objtype == ObjectType::ObjectTable as i32 => a.relation,
        NodeEnum::IndexStmt(i) => i.relation,
        NodeEnum::CreatePolicyStmt(p) => p.table,
        NodeEnum::RuleStmt(r) => r.relation,
        NodeEnum::CreateStatsStmt(s) => match s.relations.first()?.node.clone()? {
            NodeEnum::RangeVar(r) => Some(r),
            _ => None,
        },
        NodeEnum::CommentStmt(c) => {
            // `schema`, `table`, and the name of its part.
            let of_table = [ObjectType::ObjectTabconstraint, ObjectType::ObjectTrigger, ObjectType::ObjectPolicy, ObjectType::ObjectRule];
            let NodeEnum::List(l) = c.object.filter(|_| of_table.iter().any(|t| *t as i32 == c.objtype))?.node? else { return None };
            return match pg::strings(&l.items).as_slice() {
                [table, _] => Some(QName::new("public", table)),
                [schema, table, _] => Some(QName::new(schema, table)),
                _ => None,
            };
        }
        _ => None,
    };
    relation.as_ref().map(pg::qname)
}

/// Types Postgres knows without extensions (canonical short spelling, without modifiers).
pub(super) const BUILTIN_TYPES: &[&str] = &[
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

/// A type's base name: without modifiers, array brackets (`[]`, `[3]`), interval fields and
/// `pg_catalog.`.
fn base_type(t: &str) -> String {
    let t = t.trim();
    let t = t.split('[').next().unwrap_or(t).trim();
    let t = t.split('(').next().unwrap_or(t).trim();
    let t = t.strip_prefix("pg_catalog.").unwrap_or(t);
    if t == "interval" || t.starts_with("interval ") { "interval".into() } else { t.to_string() }
}

/// What is wrong with the type of a column: unknown, or of an extension the schema does not have.
pub(super) fn type_issue(data_type: &str, user: &UserTypes) -> Option<TypeIssue> {
    let base = base_type(data_type);
    let (schema, name) = type_name(&base);
    if BUILTIN_TYPES.contains(&base.as_str()) || user.names.iter().any(|u| u.name == name && schema.as_ref().is_none_or(|s| *s == u.schema)) {
        return None;
    }
    if let Some((_, ext)) = EXTENSION_TYPES.iter().find(|(ty, _)| *ty == name) {
        let message = crate::tr!("{base} richiede l'estensione {ext}", "{base} needs the extension {ext}");
        return (!user.extensions.contains(*ext)).then_some(TypeIssue { message, fix: None, guess: false });
    }
    let lower = data_type.to_lowercase();
    let fix = SUGGESTIONS.iter().find(|(from, _)| *from == base || *from == lower).map(|(_, to)| to.to_string());
    // An extension this list does not know may bring types: unknown ones are then only a warning.
    let unknown_extension = user.extensions.iter().find(|e| !EXTENSION_TYPES.iter().any(|(_, x)| x == e));
    if let (Some(ext), None) = (unknown_extension, &fix) {
        let message = crate::tr!("{data_type} non è un tipo noto: forse viene dall'estensione {ext}", "{data_type} is not a known type: it may come from the extension {ext}");
        return Some(TypeIssue { message, fix, guess: true });
    }
    let hint = fix.as_ref().map(|f| crate::tr!(": usa {f}", ": use {f}")).unwrap_or_default();
    Some(TypeIssue { message: crate::tr!("{data_type} non è un tipo PostgreSQL{hint}", "{data_type} is not a PostgreSQL type{hint}"), fix, guess: false })
}

/// Types an FK can join with an equality Postgres has (integer sizes together, text with varchar);
/// domains count as their base type, user types by their qualified name.
pub(super) fn family(t: &str, user: &UserTypes, depth: u8) -> String {
    let base = base_type(t);
    let (schema, name) = type_name(&base);
    let q = QName::new(schema.clone().unwrap_or_else(|| "public".into()), &name);
    if let Some(inner) = user.domains.get(&q).filter(|_| depth < 8) {
        return family(inner, user, depth + 1);
    }
    if schema.is_some() || base.contains('"') || user.names.contains(&q) {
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
pub(super) fn type_name(base: &str) -> (Option<String>, String) {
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

pub(super) fn facts(sql: &str) -> std::sync::Arc<TextFacts> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, Arc<TextFacts>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(f) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(sql) {
        return f.clone();
    }
    let mut f = TextFacts { relations: relations(sql), ..Default::default() };
    if let Ok(parsed) = pg_query::parse(sql, 0) {
        for st in &parsed.protobuf.stmts {
            match st.stmt.as_ref().and_then(|n| n.node.as_ref()) {
                Some(NodeEnum::AlterTableStmt(a)) => {
                    for cmd in &a.cmds {
                        if let Some(NodeEnum::AlterTableCmd(c)) = &cmd.node
                            && let Some(NodeEnum::PartitionCmd(p)) = c.def.as_ref().and_then(|d| d.node.as_ref())
                            && let Some(rv) = &p.name
                        {
                            let q = pg::qname(rv);
                            f.attached.push(if rv.schemaname.is_empty() { QName::new("public", &q.name) } else { q });
                        }
                    }
                }
                Some(NodeEnum::CreateDomainStmt(d)) => f.domain_base = d.type_name.as_ref().and_then(|t| pg::deparse_type(t).ok()),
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

/// Every relation an opaque table names: FK targets, INHERITS, LIKE, PARTITION OF (and itself).
/// `tables()` does not walk constraints, so the parse tree is searched for `RangeVar`s directly.
pub(crate) fn relations(sql: &str) -> BTreeSet<QName> {
    fn walk(v: &serde_json::Value, out: &mut BTreeSet<QName>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(rel) = m.get("relname").and_then(|r| r.as_str()) {
                    let schema = m.get("schemaname").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).unwrap_or("public");
                    out.insert(QName::new(schema, rel));
                }
                m.values().for_each(|v| walk(v, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    if let Ok(r) = pg_query::parse(sql, 0) {
        walk(&serde_json::to_value(&r.protobuf).unwrap_or_default(), &mut out);
    }
    out
}

/// The column list of an index definition is just its columns (no operator class, order,
/// collation or expression), so two such indexes can be compared by their columns.
pub(super) fn plain_columns(i: &Index) -> bool {
    let d = &i.definition;
    let Some(open) = d.find(" (").map(|p| p + 2) else { return false };
    let Some(close) = d[open..].find(')').map(|p| p + open) else { return false };
    !i.unique && !d.contains(" WHERE ") && !d.contains(" USING ") && !d.contains(" INCLUDE ") && !d.contains(" WITH (") && d[open..close] == pg::quote_list(&i.columns)
}
