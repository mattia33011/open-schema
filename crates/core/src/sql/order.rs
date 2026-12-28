//! The order among objects kept as text: each comes after the ones it names.

use super::facts::relations;
use super::pg::{quote_ident, quote_qname};
use super::plan::{calls, mentions, reads_body};
use crate::ddl::topo;
use crate::model::*;
use pg_query::NodeEnum;
use std::collections::{BTreeMap, BTreeSet};

/// The statement without the body that PostgreSQL does not read until the function runs, and whether
/// it names functions without calling them, as an aggregate does.
fn read_now(sql: &str) -> (String, bool) {
    let node = pg_query::parse(sql, 0).ok().and_then(|r| r.protobuf.stmts.first()?.stmt.clone()?.node);
    match node {
        Some(NodeEnum::DefineStmt(_)) => (sql.to_string(), true),
        Some(NodeEnum::CreateFunctionStmt(f)) if !reads_body(sql) => {
            let body = f.options.iter().find_map(|o| match &o.node {
                Some(NodeEnum::DefElem(d)) if d.defname == "as" => match &d.arg.as_ref()?.node {
                    Some(NodeEnum::List(l)) => Some(super::pg::strings(&l.items)),
                    _ => None,
                },
                _ => None,
            });
            let body = body.unwrap_or_default().join("");
            (if body.is_empty() { sql.to_string() } else { sql.replace(&body, "").replace(&body.replace('\'', "''"), "") }, false)
        }
        _ => (sql.to_string(), false),
    }
}

/// For each object the others it needs, by position. Only types, sequences and functions are looked for,
/// and the tables that a table names.
fn needs(objects: &[(&str, &QName, Vec<&str>)]) -> BTreeMap<usize, BTreeSet<usize>> {
    let names: Vec<(String, Option<String>)> = objects.iter().map(|(_, q, _)| (quote_qname(q), (q.schema == "public").then(|| quote_ident(&q.name)))).collect();
    let one = |(i, (kind, q, stmts)): (usize, &(&str, &QName, Vec<&str>))| {
        let texts: Vec<(String, bool)> = stmts.iter().map(|s| read_now(s)).collect();
        let read: BTreeSet<QName> = if *kind == "table" { stmts.iter().flat_map(|s| relations(s)).collect() } else { BTreeSet::new() };
        let used = |j: usize| {
            let (other, name, _) = &objects[j];
            let (full, bare) = &names[j];
            (*other, *name) != (*kind, *q)
                && if *other == "table" { *kind == "table" && read.contains(name) } else { texts.iter().any(|(text, by_name)| match *other {
                    "function" if !by_name => calls(text, name),
                    "function" | "type" | "sequence" => mentions(text, full) || bare.as_ref().is_some_and(|b| mentions(text, b)),
                    _ => false,
                }) }
        };
        (i, (0..objects.len()).filter(|j| used(*j)).collect())
    };
    objects.iter().enumerate().map(one).collect()
}

/// The positions in an order where each object follows the ones it needs, and otherwise stays where it is.
pub(super) fn creation(objects: &[(&str, &QName, Vec<&str>)]) -> Vec<usize> {
    topo(&needs(objects)).0
}

/// The same, with each object before the ones it needs.
pub(super) fn removal(objects: &[(&str, &QName, Vec<&str>)]) -> Vec<usize> {
    let mut users: BTreeMap<usize, BTreeSet<usize>> = (0..objects.len()).map(|i| (i, BTreeSet::new())).collect();
    for (i, needed) in needs(objects) {
        for j in needed {
            users.entry(j).or_default().insert(i);
        }
    }
    topo(&users).0
}

/// The positions of the functions that the types need, also through other functions.
pub(super) fn needed_by_types(objects: &[(&str, &QName, Vec<&str>)]) -> BTreeSet<usize> {
    let needs = needs(objects);
    let mut out: BTreeSet<usize> = (0..objects.len()).filter(|i| objects[*i].0 == "type").collect();
    loop {
        let more: BTreeSet<usize> = out.iter().flat_map(|i| &needs[i]).copied().filter(|j| !out.contains(j)).collect();
        if more.is_empty() {
            return out.into_iter().filter(|i| objects[*i].0 == "function").collect();
        }
        out.extend(more);
    }
}
