//! Small helpers around `pg_query`: deparsing fragments, canonical type names, identifier quoting.

use crate::model::QName;
use pg_query::protobuf::{self, KeywordKind, Node, ResTarget, SelectStmt};
use pg_query::{DeparseOptions, NodeEnum};

/// Text of a `String` node list, e.g. `keys`, `fk_attrs`, `names`.
pub fn strings(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .filter_map(|n| match &n.node {
            Some(NodeEnum::String(s)) => Some(s.sval.clone()),
            _ => None,
        })
        .collect()
}

pub fn qname(rv: &protobuf::RangeVar) -> QName {
    let schema = if rv.schemaname.is_empty() { "public" } else { &rv.schemaname };
    QName::new(schema, &rv.relname)
}

/// Canonical text of an expression node, via `SELECT <expr>`.
/// `public` when no schema is stated.
pub(super) fn qname_of(names: &[String]) -> Option<QName> {
    match names {
        [name] => Some(QName::new("public", name)),
        [schema, name] => Some(QName::new(schema, name)),
        _ => None,
    }
}

pub fn deparse_expr(node: &Node) -> Result<String, String> {
    let target = Node {
        node: Some(NodeEnum::ResTarget(Box::new(ResTarget { val: Some(Box::new(node.clone())), ..Default::default() }))),
    };
    let sel = NodeEnum::SelectStmt(Box::new(SelectStmt {
        target_list: vec![target],
        op: protobuf::SetOperation::SetopNone as i32,
        limit_option: protobuf::LimitOption::Default as i32,
        ..Default::default()
    }));
    let text = sel.deparse(DeparseOptions::default()).map_err(|e| e.to_string())?;
    text.strip_prefix("SELECT ").map(str::to_string).ok_or_else(|| format!("unexpected deparse: {text}"))
}

/// Canonical short type name for a `TypeName` node.
pub fn deparse_type(tn: &protobuf::TypeName) -> Result<String, String> {
    let mut tn = tn.clone();
    // The deparser prints `pg_catalog.bpchar` without a length as `char`, which means `char(1)`.
    let bpchar = |n: &Node| matches!(&n.node, Some(NodeEnum::String(s)) if s.sval == "bpchar");
    if tn.typmods.is_empty() && tn.names.last().is_some_and(bpchar) {
        tn.names.drain(..tn.names.len() - 1);
    }
    let col = Node {
        node: Some(NodeEnum::ColumnDef(Box::new(protobuf::ColumnDef {
            colname: "c".into(),
            type_name: Some(tn),
            is_local: true,
            ..Default::default()
        }))),
    };
    let stmt = NodeEnum::CreateStmt(protobuf::CreateStmt {
        relation: Some(protobuf::RangeVar { relname: "t".into(), inh: true, relpersistence: "p".into(), ..Default::default() }),
        table_elts: vec![col],
        oncommit: protobuf::OnCommitAction::OncommitNoop as i32,
        ..Default::default()
    });
    let text = stmt.deparse(DeparseOptions::default()).map_err(|e| e.to_string())?;
    let inner = text
        .strip_prefix("CREATE TABLE t (c ")
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| format!("unexpected deparse: {text}"))?;
    Ok(normalize_type(inner))
}

/// Maps Postgres spellings to the short canonical form (SPEC §2.2): `int8` → `bigint`,
/// `timestamp with time zone` → `timestamptz`, `numeric(10, 2)` → `numeric(10,2)`.
pub fn normalize_type(t: &str) -> String {
    // `timestamp(3) with time zone` puts the zone after the modifier: strip it and remember it.
    let tz = t.contains(" with time zone");
    let t = t.trim().replace(" with time zone", "").replace(" without time zone", "");
    let (base, suffix) = match t.find(['(', '[']) {
        Some(i) => (t[..i].trim().to_string(), t[i..].to_string()),
        None => (t.clone(), String::new()),
    };
    let base = match (tz, base.as_str()) {
        (true, "timestamp" | "pg_catalog.timestamp") => "timestamptz".to_string(),
        (true, "time" | "pg_catalog.time") => "timetz".to_string(),
        _ => base,
    };
    let short = match base.as_str() {
        "int8" | "pg_catalog.int8" => "bigint",
        "int" | "int4" | "pg_catalog.int4" => "integer",
        "int2" | "pg_catalog.int2" => "smallint",
        "float8" | "pg_catalog.float8" => "double precision",
        "float4" | "pg_catalog.float4" => "real",
        "bool" | "pg_catalog.bool" => "boolean",
        "character varying" | "pg_catalog.varchar" => "varchar",
        // Bare `bpchar` has no length limit, unlike `char` (= `char(1)`): only a sized one is `char`.
        "bpchar" | "pg_catalog.bpchar" if !suffix.starts_with('(') => "bpchar",
        "character" | "bpchar" | "pg_catalog.bpchar" => "char",
        "decimal" | "pg_catalog.numeric" => "numeric",
        "pg_catalog.timestamptz" => "timestamptz",
        "pg_catalog.timestamp" => "timestamp",
        "pg_catalog.timetz" => "timetz",
        "pg_catalog.time" => "time",
        "pg_catalog.interval" => "interval",
        other => other.strip_prefix("pg_catalog.").unwrap_or(other),
    };
    format!("{short}{}", suffix.replace(", ", ","))
}

/// Double-quotes an identifier unless it is a plain lowercase name that is not a reserved word.
pub fn quote_ident(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$');
    if plain && !is_reserved(name) {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// Only called with plain non-empty names (pg_query aborts on empty input).
pub(crate) fn is_reserved(name: &str) -> bool {
    pg_query::scan_tokens(name).map_or(true, |tokens| {
        tokens.first().is_some_and(|t| t.keyword_kind == KeywordKind::ReservedKeyword as i32 || t.keyword_kind == KeywordKind::TypeFuncNameKeyword as i32)
    })
}

pub fn quote_qname(q: &QName) -> String {
    format!("{}.{}", quote_ident(&q.schema), quote_ident(&q.name))
}

pub fn quote_list(names: &[String]) -> String {
    names.iter().map(|n| quote_ident(n)).collect::<Vec<_>>().join(", ")
}

/// SQL string literal with standard-conforming escaping.
pub fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_normalize_to_short_form() {
        for (src, want) in [
            ("int8", "bigint"),
            ("pg_catalog.int4", "integer"),
            ("character varying(35)", "varchar(35)"),
            ("timestamp with time zone", "timestamptz"),
            ("timestamp(3) with time zone", "timestamptz(3)"),
            ("numeric(10, 2)", "numeric(10,2)"),
            ("text[]", "text[]"),
            ("public.mood", "public.mood"),
        ] {
            assert_eq!(normalize_type(src), want, "{src}");
        }
    }

    #[test]
    fn identifiers_are_quoted_only_when_needed() {
        assert_eq!(quote_ident("orders"), "orders");
        assert_eq!(quote_ident("Price"), "\"Price\"");
        assert_eq!(quote_ident("user"), "\"user\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_ident("name"), "name");
    }

    #[test]
    fn literals_escape_quotes() {
        assert_eq!(literal("it's"), "'it''s'");
    }
}
