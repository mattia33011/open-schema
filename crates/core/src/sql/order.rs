//! The order among statements: each comes after the ones that make what it names.

use super::facts::{type_name, BUILTIN_TYPES};
use crate::ddl::topo;
use crate::model::QName;
use pg_query::protobuf::{AlterTableType, ConstrType, ObjectType, RangeVar};
use pg_query::{Node, NodeEnum};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Space {
    Schema,
    Relation,
    Type,
    Function,
}

type Name = (Space, QName);

/// What a statement makes and what it needs to find when it runs.
#[derive(Default)]
struct Names {
    makes: BTreeSet<Name>,
    uses: BTreeSet<Name>,
    /// The table whose columns it changes.
    columns_of: Option<QName>,
    /// The table it gives a unique index to, which a foreign key may need.
    key_of: Option<QName>,
    /// The table a foreign key points at.
    points_at: Option<QName>,
}

/// The parts of a name written as a list.
fn parts(v: Option<&Value>) -> Vec<&str> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.pointer("/node/String/sval")?.as_str()).collect()
}

fn named(parts: &[&str]) -> Option<QName> {
    match parts {
        [] => None,
        [name] => Some(QName::new("public", *name)),
        [.., schema, name] => Some(QName::new(*schema, *name)),
    }
}

fn relation(r: &RangeVar) -> QName {
    QName::new(if r.schemaname.is_empty() { "public" } else { &r.schemaname }, &r.relname)
}

/// The relations in the texts below `v`, as `nextval('public.s')` and `'public.s'::regclass` have them.
fn in_texts(v: &Value, out: &mut BTreeSet<Name>) {
    match v {
        Value::Object(m) => {
            if let Some(text) = m.get("Sval").and_then(|s| s.get("sval")?.as_str()) {
                let (schema, name) = type_name(text);
                out.insert((Space::Relation, QName::new(schema.unwrap_or_else(|| "public".into()), name)));
            }
            m.values().for_each(|v| in_texts(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| in_texts(v, out)),
        _ => {}
    }
}

/// What the tree names. The body of a function, when it is a text, is not read until the function runs.
fn walk(v: &Value, defines: bool, out: &mut BTreeSet<Name>) {
    let Value::Object(m) = v else {
        v.as_array().into_iter().flatten().for_each(|v| walk(v, defines, out));
        return;
    };
    if let Some(name) = m.get("relname").and_then(Value::as_str) {
        let schema = m.get("schemaname").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("public");
        out.insert((Space::Relation, QName::new(schema, name)));
    }
    let function = parts(m.get("funcname").or(m.get("objname")));
    out.extend(named(&function).map(|q| (Space::Function, q)));
    if matches!(function.last(), Some(&("nextval" | "currval" | "setval"))) {
        in_texts(m.get("args").unwrap_or(&Value::Null), out);
    }
    if m.contains_key("typemod") {
        let mut names = parts(m.get("names"));
        if m.get("pct_type") == Some(&Value::Bool(true)) {
            names.pop();
            out.extend(named(&names).map(|q| (Space::Relation, q)));
        } else if names.len() > 1 || names.first().is_some_and(|n| !BUILTIN_TYPES.contains(n)) {
            out.extend(named(&names).map(|q| (Space::Type, q)));
        }
        // An aggregate names its functions as if they were types.
        out.extend(named(&names).filter(|_| defines).map(|q| (Space::Function, q)));
    }
    if m.get("type_name").is_some_and(|t| parts(t.get("names")).last() == Some(&"regclass")) {
        in_texts(m.get("arg").unwrap_or(&Value::Null), out);
    }
    if m.get("defname").and_then(Value::as_str) == Some("owned_by") {
        let column = parts(v.pointer("/arg/node/List/items"));
        out.extend(column.split_last().and_then(|(_, table)| named(table)).map(|q| (Space::Relation, q)));
    }
    for (k, v) in m {
        walk(v, defines || matches!(k.as_str(), "DefineStmt" | "CreateRangeStmt"), out);
    }
}

fn read(sql: &str) -> Names {
    let mut out = Names::default();
    let Some(node) = pg_query::parse(sql, 0).ok().and_then(|r| r.protobuf.stmts.first()?.stmt.clone()?.node) else { return out };
    walk(&serde_json::to_value(&node).unwrap_or_default(), false, &mut out.uses);
    let list = |v: &[Node]| named(&v.iter().filter_map(super::plan::text_of).collect::<Vec<_>>());
    let relation = |r: &Option<RangeVar>| r.as_ref().map(relation);
    let (spaces, name): (&[Space], Option<QName>) = match &node {
        NodeEnum::CreateSchemaStmt(s) => (&[Space::Schema], Some(QName::new("", &s.schemaname))),
        NodeEnum::CreateExtensionStmt(e) => {
            let schema = e.options.iter().find_map(|o| match &o.node {
                Some(NodeEnum::DefElem(d)) if d.defname == "schema" => super::plan::text_of(d.arg.as_ref()?),
                _ => None,
            });
            out.uses.extend(schema.map(|s| (Space::Schema, QName::new("", s))));
            (&[], None)
        }
        NodeEnum::CreateEnumStmt(t) => (&[Space::Type], list(&t.type_name)),
        NodeEnum::CreateRangeStmt(t) => (&[Space::Type], list(&t.type_name)),
        NodeEnum::CreateDomainStmt(t) => (&[Space::Type], list(&t.domainname)),
        NodeEnum::AlterDomainStmt(d) => {
            out.uses.extend(list(&d.type_name).map(|q| (Space::Type, q)));
            (&[], None)
        }
        NodeEnum::CompositeTypeStmt(t) => (&[Space::Type], relation(&t.typevar)),
        NodeEnum::CreateSeqStmt(s) => (&[Space::Relation], relation(&s.sequence)),
        NodeEnum::CreateFunctionStmt(f) => (&[Space::Function], list(&f.funcname)),
        NodeEnum::DefineStmt(d) if d.kind == ObjectType::ObjectAggregate as i32 => (&[Space::Function], list(&d.defnames)),
        NodeEnum::DefineStmt(d) if d.kind == ObjectType::ObjectType as i32 => (&[Space::Type], list(&d.defnames)),
        // Every table and view is also a type.
        NodeEnum::CreateStmt(t) => (&[Space::Relation, Space::Type], relation(&t.relation)),
        NodeEnum::ViewStmt(v) => (&[Space::Relation, Space::Type], relation(&v.view)),
        NodeEnum::CreateTableAsStmt(t) => (&[Space::Relation, Space::Type], t.into.as_ref().and_then(|i| relation(&i.rel))),
        NodeEnum::IndexStmt(i) => {
            out.key_of = relation(&i.relation).filter(|_| i.unique);
            (&[Space::Relation], relation(&i.relation).map(|t| QName::new(t.schema, &i.idxname)))
        }
        // `schema.table` or `schema.table.column`.
        NodeEnum::CommentStmt(c) => {
            if let Some(NodeEnum::List(l)) = c.object.as_ref().and_then(|o| o.node.as_ref()) {
                let names: Vec<&str> = l.items.iter().filter_map(super::plan::text_of).collect();
                out.uses.extend([Some(&names[..]), names.split_last().map(|(_, n)| n)].into_iter().flatten().filter_map(named).map(|q| (Space::Relation, q)));
            }
            (&[], None)
        }
        NodeEnum::AlterTableStmt(a) => {
            use AlterTableType::{AtAddColumn, AtAddConstraint, AtAlterColumnType, AtDropColumn};
            let on = relation(&a.relation);
            for c in &a.cmds {
                let Some(NodeEnum::AlterTableCmd(c)) = &c.node else { continue };
                if [AtAddColumn, AtAlterColumnType, AtDropColumn].iter().any(|t| *t as i32 == c.subtype) {
                    out.columns_of = on.clone();
                }
                if let Some(NodeEnum::Constraint(k)) = c.def.as_ref().filter(|_| c.subtype == AtAddConstraint as i32).and_then(|d| d.node.as_ref()) {
                    out.key_of = on.clone().filter(|_| k.contype == ConstrType::ConstrPrimary as i32 || k.contype == ConstrType::ConstrUnique as i32);
                    out.points_at = relation(&k.pktable);
                }
            }
            (&[], None)
        }
        _ => (&[], None),
    };
    out.makes = name.map(|q| spaces.iter().map(|s| (*s, q.clone())).collect()).unwrap_or_default();
    // Itself, and the others with the same name and other parameters.
    out.uses.retain(|n| !out.makes.contains(n));
    out
}

/// For each statement the others that make what it names, by position.
fn needs(all: &[Names]) -> BTreeMap<usize, BTreeSet<usize>> {
    let mut makers: BTreeMap<&Name, Vec<usize>> = BTreeMap::new();
    all.iter().enumerate().for_each(|(i, n)| n.makes.iter().for_each(|m| makers.entry(m).or_default().push(i)));
    all.iter().enumerate().map(|(i, n)| (i, n.uses.iter().filter_map(|u| makers.get(u)).flatten().copied().collect())).collect()
}

/// The positions in an order where each statement follows the ones it needs, and otherwise stays where it is.
pub(super) fn creation(statements: &[&str]) -> Vec<usize> {
    let all: Vec<Names> = statements.iter().map(|s| read(s)).collect();
    let mut needs = needs(&all);
    // The columns of a table change before what reads them is made, unless the change needs that first.
    let changes: Vec<(usize, &QName)> = all.iter().enumerate().filter_map(|(i, n)| Some((i, n.columns_of.as_ref()?))).collect();
    for (i, n) in all.iter().enumerate() {
        let first = |j: usize| j < i || (!n.makes.is_empty() && j > i && all[j].uses.is_disjoint(&n.makes));
        let before = changes.iter().filter(|(j, q)| first(*j) && n.uses.contains(&(Space::Relation, (*q).clone()))).map(|(j, _)| *j);
        let keys = all.iter().enumerate().filter(|(j, k)| *j != i && k.key_of.is_some() && k.key_of == n.points_at).map(|(j, _)| j);
        needs.entry(i).or_default().extend(before.chain(keys));
    }
    topo(&needs).0
}

/// For each object, given with its statements, the others that it names, by position.
pub(super) fn named_by(objects: &[Vec<&str>]) -> BTreeMap<usize, BTreeSet<usize>> {
    let of = |stmts: &Vec<&str>| {
        let mut out = Names::default();
        for n in stmts.iter().map(|s| read(s)) {
            out.makes.extend(n.makes);
            out.uses.extend(n.uses);
        }
        out.uses.retain(|n| !out.makes.contains(n));
        out
    };
    needs(&objects.iter().map(of).collect::<Vec<_>>())
}

/// The positions in an order where each object comes before the ones it names.
pub(super) fn removal(objects: &[Vec<&str>]) -> Vec<usize> {
    let mut users: BTreeMap<usize, BTreeSet<usize>> = (0..objects.len()).map(|i| (i, BTreeSet::new())).collect();
    for (i, named) in named_by(objects) {
        for j in named {
            users.entry(j).or_default().insert(i);
        }
    }
    topo(&users).0
}

/// The table a statement of the database gives a foreign key to, the name of the key and the table it points at.
pub(super) fn foreign_key(sql: &str) -> Option<(QName, String, QName)> {
    let node = pg_query::parse(sql, 0).ok()?.protobuf.stmts.first()?.stmt.clone()?.node?;
    let NodeEnum::AlterTableStmt(a) = node else { return None };
    let [Some(NodeEnum::AlterTableCmd(c))] = a.cmds.iter().map(|c| c.node.as_ref()).collect::<Vec<_>>()[..] else { return None };
    let Some(NodeEnum::Constraint(k)) = c.def.as_ref()?.node.as_ref() else { return None };
    Some((relation(a.relation.as_ref()?), k.conname.clone(), relation(k.pktable.as_ref()?)))
}

/// The tables, views, sequences, indexes and types that a statement makes: they share their names.
pub(super) fn relations_made(sql: &str) -> BTreeSet<QName> {
    read(sql).makes.into_iter().filter(|(space, _)| matches!(space, Space::Relation | Space::Type)).map(|(_, q)| q).collect()
}

/// Whether a statement names the relation, also as `nextval('public.s'::regclass)` does.
pub(super) fn names_relation(sql: &str, q: &QName) -> bool {
    read(sql).uses.contains(&(Space::Relation, q.clone()))
}

/// Whether a statement names the type, as a function that returns the rows of a table does.
pub(super) fn names_type(sql: &str, q: &QName) -> bool {
    read(sql).uses.contains(&(Space::Type, q.clone()))
}
