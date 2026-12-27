//! Full creation script in dependency order (SPEC §4). Used by "DDL completo", apply on an empty
//! database and the Flyway baseline.

use crate::compare::same::owner_apart;
use crate::model::*;
use crate::project::layout::stmt_rank;
use crate::sql::pg::quote_ident;
use crate::sql::write::{comment_statements, create_statement, fk_statement, owner_statement};
use std::collections::{BTreeMap, BTreeSet};

fn stmt(sql: &str) -> String {
    crate::sql::write::terminate(sql.trim_end().trim_end_matches(';'))
}

/// Kahn's algorithm with a deterministic tie-break (smallest name first). `deps[n]` are the nodes
/// `n` must come after; unknown deps are ignored. When only cycles remain, the smallest remaining
/// node is released and reported in the second value.
pub(crate) fn topo<K: Ord + Clone>(deps: &BTreeMap<K, BTreeSet<K>>) -> (Vec<K>, BTreeSet<K>) {
    let mut done: BTreeSet<K> = BTreeSet::new();
    let mut order = vec![];
    let mut forced = BTreeSet::new();
    while order.len() < deps.len() {
        let ready = deps.iter().find(|(k, d)| !done.contains(*k) && d.iter().all(|x| done.contains(x) || !deps.contains_key(x)));
        let next = match ready {
            Some((k, _)) => k.clone(),
            None => {
                let k = deps.keys().find(|k| !done.contains(*k)).expect("remaining node").clone();
                forced.insert(k.clone());
                k
            }
        };
        done.insert(next.clone());
        order.push(next);
    }
    (order, forced)
}

/// Function names (lowercase, unqualified) called in column defaults, generated columns or checks.
pub(crate) fn functions_used_by_tables(schema: &Schema) -> BTreeSet<String> {
    let mut texts = vec![];
    for t in schema.tables.values() {
        for c in &t.columns {
            texts.extend(c.default.iter().cloned().chain(c.generated.iter().map(|g| g.expr.clone())));
        }
        for c in &t.constraints {
            if let ConstraintKind::Check { expr } = &c.kind {
                texts.push(expr.clone());
            }
        }
    }
    let mut used = BTreeSet::new();
    for o in schema.opaque.iter().filter(|o| o.kind == "function") {
        if let Some(q) = &o.name {
            let needle = format!("{}(", q.name.to_lowercase());
            if texts.iter().any(|t| t.to_lowercase().contains(&needle)) {
                used.insert(q.name.to_lowercase());
            }
        }
    }
    used
}

/// Relations a view's query reads, as `schema.name` (unqualified → `public`).
pub(crate) fn view_deps(sql: &str) -> BTreeSet<String> {
    match pg_query::parse(sql, 0) {
        Ok(r) => r.tables().into_iter().map(|t| if t.contains('.') { t } else { format!("public.{t}") }).collect(),
        Err(_) => BTreeSet::new(),
    }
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

/// Annotations are Project metadata, not part of what reaches the database.
fn without_annotations(t: &Table) -> Table {
    let mut t = t.clone();
    t.annotations.clear();
    t.columns.iter_mut().for_each(|c| c.annotations.clear());
    t.constraints.iter_mut().for_each(|c| c.annotations.clear());
    t
}

/// Whether the primary key or a UNIQUE constraint of `t` is on exactly these columns; none stand for
/// the primary key.
fn has_key(t: &Table, columns: &[String]) -> bool {
    let wanted: BTreeSet<&String> = columns.iter().collect();
    wanted.is_empty()
        || t.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } if columns.iter().collect::<BTreeSet<_>>() == wanted))
}

/// The whole schema as an ordered list of statements, each ending with `;`.
pub fn full_script(schema: &Schema) -> Vec<String> {
    let mut out = vec!["SET check_function_bodies = false;".to_string()];
    // Per kind: creations before the changes and comments that refer to them.
    let of_kind = |k: &'static str| {
        let mut v: Vec<&Opaque> = schema.opaque.iter().filter(|o| o.kind == k).collect();
        v.sort_by_key(|o| stmt_rank(&o.sql));
        v.into_iter()
    };

    out.extend(of_kind("extension").map(|o| stmt(&o.sql)));
    let declared: BTreeSet<String> = of_kind("schema").filter_map(|o| o.name.as_ref().map(|q| q.name.clone())).collect();
    out.extend(of_kind("schema").map(|o| stmt(&o.sql)));
    let used: BTreeSet<&str> = schema.tables.keys().map(|q| q.schema.as_str()).collect();
    for s in used.into_iter().filter(|s| *s != "public" && !declared.contains(*s)) {
        out.push(format!("CREATE SCHEMA {};", quote_ident(s)));
    }
    out.extend(of_kind("type").map(|o| stmt(&o.sql)));
    // Their owners are given after the tables, whose defaults may read them.
    let mut owned = vec![];
    for o in of_kind("sequence") {
        match owner_apart(o) {
            Some((create, owner)) => {
                out.push(stmt(&create));
                owned.push(stmt(&owner));
            }
            None => out.push(stmt(&o.sql)),
        }
    }

    let early = functions_used_by_tables(schema);
    let is_early = |o: &&Opaque| o.name.as_ref().is_some_and(|q| early.contains(&q.name.to_lowercase()));
    out.extend(of_kind("function").filter(is_early).map(|o| stmt(&o.sql)));

    // Tables (modeled and opaque) in FK order: referenced first. A modeled table's FKs follow it
    // when the target already exists; FKs in a cycle, or towards an opaque table (whose keys are
    // added by its own opaque statements), come after all tables and their parts.
    let opaque_tables: BTreeMap<QName, &Opaque> = of_kind("table").filter(|o| stmt_rank(&o.sql) == 0).filter_map(|o| o.name.clone().map(|q| (q, o))).collect();
    let mut deps: BTreeMap<QName, BTreeSet<QName>> = schema
        .tables
        .iter()
        .map(|(q, t)| (q.clone(), t.foreign_keys.iter().map(|f| f.ref_table.clone()).filter(|r| r != q).collect()))
        .collect();
    for (q, o) in &opaque_tables {
        let refs = relations(&o.sql).into_iter().filter(|r| r != q).collect();
        deps.insert(q.clone(), refs);
    }
    let (order, _) = topo(&deps);
    let mut created: BTreeSet<&QName> = BTreeSet::new();
    let mut deferred = vec![];
    for q in &order {
        created.insert(q);
        let Some(t) = schema.tables.get(q) else {
            out.push(stmt(&opaque_tables[q].sql));
            continue;
        };
        out.push(create_statement(&without_annotations(t)));
        let indexes = t.indexes.iter().map(|i| stmt(&i.definition));
        // A self-reference to columns no primary key or UNIQUE covers needs a unique index of the
        // table: then the indexes go before the foreign keys.
        let first = t.foreign_keys.iter().any(|f| &f.ref_table == q && !has_key(t, &f.ref_columns));
        if first {
            out.extend(indexes.clone());
        }
        for fk in &t.foreign_keys {
            let target_opaque = opaque_tables.contains_key(&fk.ref_table);
            let ready = &fk.ref_table == q || (!target_opaque && (created.contains(&fk.ref_table) || !schema.tables.contains_key(&fk.ref_table)));
            let s = stmt(&fk_statement(q, fk));
            if ready { out.push(s) } else { deferred.push(s) }
        }
        if !first {
            out.extend(indexes);
        }
    }
    out.extend(of_kind("table-part").map(|o| stmt(&o.sql)));
    out.extend(deferred);
    out.extend(owned);

    out.extend(of_kind("function").filter(|o| !is_early(o)).map(|o| stmt(&o.sql)));

    // Views in dependency order among themselves.
    let views: Vec<&Opaque> = of_kind("view").collect();
    let key = |o: &Opaque| o.name.as_ref().map(|q| q.to_string()).unwrap_or_default();
    // Several statements share a view's key (CREATE, OWNER, COMMENT): merge their dependencies.
    let mut vdeps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for v in &views {
        let k = key(v);
        let mut d = view_deps(&v.sql);
        d.remove(&k); // `tables()` includes the view being created
        vdeps.entry(k).or_default().extend(d);
    }
    let (vorder, _) = topo(&vdeps);
    for k in vorder {
        out.extend(views.iter().filter(|v| key(v) == k).map(|v| stmt(&v.sql)));
    }

    out.extend(of_kind("trigger").map(|o| stmt(&o.sql)));
    let placed = ["extension", "schema", "type", "sequence", "function", "view", "trigger", "table", "table-part"];
    out.extend(schema.opaque.iter().filter(|o| !placed.contains(&o.kind.as_str())).map(|o| stmt(&o.sql)));

    for t in schema.tables.values() {
        out.extend(comment_statements(t));
        out.extend(owner_statement(t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topo_orders_dependencies_and_breaks_cycles() {
        let d: BTreeMap<&str, BTreeSet<&str>> = [("a", ["b"].into()), ("b", ["c"].into()), ("c", BTreeSet::new()), ("x", ["y"].into()), ("y", ["x"].into())].into();
        let (order, forced) = topo(&d);
        assert_eq!(order, ["c", "b", "a", "x", "y"]);
        assert_eq!(forced, ["x"].into());
    }
}
