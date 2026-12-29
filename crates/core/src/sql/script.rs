//! The full creation script of PostgreSQL, in dependency order (SPEC §4).

use super::facts::relations;
use super::order;
use super::pg::quote_ident;
use super::plan::reads_body;
use super::same::{owner_apart, role_of};
use super::write::{comment_statements, create_statement, not_valid_statements, fk_statement, owner_statement};
use crate::compare::sequence_owners;
use crate::ddl::{functions_used_by_tables, topo};
use crate::model::*;
use crate::project::layout::stmt_rank;
use std::collections::{BTreeMap, BTreeSet};

fn stmt(sql: &str) -> String {
    crate::sql::write::terminate(sql.trim_end().trim_end_matches(';'))
}

/// Relations a view's query reads, as `schema.name` (unqualified → `public`).
pub(crate) fn view_deps(sql: &str) -> BTreeSet<String> {
    match pg_query::parse(sql, 0) {
        Ok(r) => r.tables().into_iter().map(|t| if t.contains('.') { t } else { format!("public.{t}") }).collect(),
        Err(_) => BTreeSet::new(),
    }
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
    // A type may need another one, or a function; the other changes and comments follow.
    let texts = |v: &[&Opaque]| -> Vec<(&str, QName, String)> { v.iter().map(|o| (if o.kind == "type" { "type" } else { "function" }, o.name.clone().unwrap_or_else(|| QName::new("", "")), o.sql.clone())).collect() };
    let sorted = |v: Vec<&'_ Opaque>, removed: bool| -> (Vec<usize>, BTreeSet<usize>) {
        let t = texts(&v);
        let t: Vec<(&str, &QName, Vec<&str>)> = t.iter().map(|(k, q, s)| (*k, q, vec![s.as_str()])).collect();
        (order::creation(&t), if removed { order::needed_by_types(&t) } else { BTreeSet::new() })
    };
    let first = |k: &'static str| of_kind(k).filter(|o| stmt_rank(&o.sql) == 0);
    let types_and_functions: Vec<&Opaque> = first("type").chain(first("function")).collect();
    let types = first("type").count();
    let (by_need, needed) = sorted(types_and_functions.clone(), true);
    out.extend(by_need.into_iter().filter(|i| *i < types || needed.contains(i)).map(|i| stmt(&types_and_functions[i].sql)));
    out.extend(of_kind("type").filter(|o| stmt_rank(&o.sql) != 0).map(|o| stmt(&o.sql)));
    let placed_functions: BTreeSet<&str> = needed.iter().map(|i| types_and_functions[*i].sql.as_str()).collect();
    let functions = |keep: &dyn Fn(&&Opaque) -> bool| -> Vec<String> {
        let all: Vec<&Opaque> = of_kind("function").filter(|o| !placed_functions.contains(o.sql.as_str())).filter(keep).collect();
        let (creations, others): (Vec<&Opaque>, Vec<&Opaque>) = all.into_iter().partition(|o| stmt_rank(&o.sql) == 0);
        sorted(creations.clone(), false).0.into_iter().map(|i| creations[i]).chain(others).map(|o| stmt(&o.sql)).collect()
    };
    // Their owners are given after the tables, whose defaults may read them.
    let mut owned = vec![];
    // The role goes after that of the tables: a column owns a sequence only when both have the same.
    let mut roles = vec![];
    let of_column = sequence_owners(&super::postgres::Postgres, schema);
    let owns = |q: &Option<QName>| q.as_ref().is_some_and(|q| of_column.contains_key(q)) || of_kind("sequence").any(|o| o.name == *q && owner_apart(o).is_some());
    for o in of_kind("sequence") {
        if role_of(o).is_some() && owns(&o.name) {
            roles.push(stmt(&o.sql));
            continue;
        }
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
    out.extend(functions(&is_early));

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
        out.extend(not_valid_statements(&without_annotations(t)).iter().map(|s| stmt(s)));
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

    // A body that is read at once needs the views it names.
    let view_names: BTreeSet<&QName> = of_kind("view").filter_map(|o| o.name.as_ref()).collect();
    let on_view = |o: &&Opaque| !is_early(o) && reads_body(&o.sql) && relations(&o.sql).iter().any(|r| view_names.contains(r));
    out.extend(functions(&|o| !is_early(o) && !on_view(o)));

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

    out.extend(functions(&on_view));
    out.extend(of_kind("trigger").map(|o| stmt(&o.sql)));
    let placed = ["extension", "schema", "type", "sequence", "function", "view", "trigger", "table", "table-part"];
    out.extend(schema.opaque.iter().filter(|o| !placed.contains(&o.kind.as_str())).map(|o| stmt(&o.sql)));

    for t in schema.tables.values() {
        out.extend(comment_statements(t));
        out.extend(owner_statement(t));
    }
    out.extend(roles);
    out
}
