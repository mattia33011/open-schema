//! An index of a partitioned table written one table at a time: `ON ONLY` the table, one on each partition,
//! and `ALTER INDEX … ATTACH PARTITION`. A partition made after the first already has its own index, so
//! PostgreSQL refuses the last.
//!
//! And the index of a partition with a name of its own: one like that of the partitioned table is a piece of it, if
//! it is made first.

use super::pg::{literal, qname, quote_qname};
use super::read::object_name;
use crate::model::*;
use crate::plan::Step;
use pg_query::protobuf::{AlterTableStmt, IndexStmt, ObjectType};
use pg_query::{DeparseOptions, Node, NodeEnum};
use std::collections::{BTreeMap, BTreeSet};

fn node(sql: &str) -> Option<NodeEnum> {
    let mut stmts = pg_query::parse(sql, 0).ok()?.protobuf.stmts;
    stmts.pop().filter(|_| stmts.is_empty())?.stmt?.node
}

/// The two names of an `ATTACH PARTITION`.
fn attach(a: &AlterTableStmt) -> Option<(QName, QName)> {
    let [Node { node: Some(NodeEnum::AlterTableCmd(c)) }] = a.cmds.as_slice() else { return None };
    match c.def.as_deref()?.node.as_ref()? {
        NodeEnum::PartitionCmd(p) => Some((qname(a.relation.as_ref()?), qname(p.name.as_ref()?))),
        _ => None,
    }
}

struct Index {
    at: usize,
    table: QName,
    stmt: Box<IndexStmt>,
}

/// Where every partition is made as one (`PARTITION OF`) and has its index attached, the index of the
/// partitioned table is written without `ONLY`: it makes the others.
pub(super) fn whole_indexes(s: &mut Schema) {
    if !s.opaque.iter().any(|o| o.name.is_none() && o.sql.contains("ATTACH")) {
        return;
    }
    let mut indexes: BTreeMap<QName, Index> = BTreeMap::new();
    let mut partitions: BTreeMap<QName, BTreeSet<QName>> = BTreeMap::new();
    let mut attached: Vec<(usize, QName, QName)> = vec![];
    // Those with a partition that was a table before stay as they are.
    let mut apart: BTreeSet<QName> = BTreeSet::new();
    for (at, o) in s.opaque.iter().enumerate().filter(|(_, o)| o.name.is_none() || matches!(o.kind.as_str(), "table" | "table-part")) {
        match node(&o.sql) {
            Some(NodeEnum::IndexStmt(stmt)) => {
                if let Some(table) = stmt.relation.as_ref().map(qname) {
                    indexes.insert(QName::new(&table.schema, &stmt.idxname), Index { at, table, stmt });
                }
            }
            Some(NodeEnum::CreateStmt(c)) if c.partbound.is_some() => {
                if let (Some(NodeEnum::RangeVar(parent)), Some(q)) = (c.inh_relations.first().and_then(|n| n.node.as_ref()), &c.relation) {
                    partitions.entry(qname(parent)).or_default().insert(qname(q));
                }
            }
            Some(NodeEnum::AlterTableStmt(a)) => match attach(&a) {
                Some((parent, child)) if a.objtype == ObjectType::ObjectIndex as i32 => attached.push((at, parent, child)),
                Some((parent, _)) => {
                    apart.insert(parent);
                }
                None => {}
            },
            _ => {}
        }
    }
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    // A partition may have partitions: from the last ones up.
    while let Some(name) = indexes.iter().find(|(name, i)| is_whole(name, i, &indexes, &partitions, &attached) && !apart.contains(&i.table)).map(|(n, _)| n.clone()) {
        for (at, _, child) in attached.iter().filter(|(_, parent, _)| *parent == name) {
            // One with a name of its own stays, as the index of its partition.
            let piece = indexes.remove(child).filter(|i| is_usual(&child.name, &i.stmt)).map(|i| i.at);
            gone.extend([Some(*at), piece].into_iter().flatten());
        }
        let Some(i) = indexes.get_mut(&name) else { break };
        i.stmt.relation.iter_mut().for_each(|r| r.inh = true);
        if let Ok(sql) = NodeEnum::IndexStmt(i.stmt.clone()).deparse(DeparseOptions::default()) {
            s.opaque[i.at].sql = sql;
        }
    }
    let mut at = 0..;
    s.opaque.retain(|_| at.next().is_some_and(|i| !gone.contains(&i)));
}

fn is_whole(name: &QName, i: &Index, indexes: &BTreeMap<QName, Index>, partitions: &BTreeMap<QName, BTreeSet<QName>>, attached: &[(usize, QName, QName)]) -> bool {
    let only = |i: &Index| i.stmt.relation.as_ref().is_some_and(|r| !r.inh);
    let on: BTreeSet<&QName> = attached.iter().filter(|(_, parent, _)| parent == name).filter_map(|(_, _, child)| indexes.get(child)).filter(|c| !only(c)).map(|c| &c.table).collect();
    only(i) && partitions.get(&i.table).is_some_and(|p| p.iter().collect::<BTreeSet<_>>() == on)
}

/// The name that PostgreSQL gives to an index, with the number that makes it free.
fn is_usual(name: &str, i: &IndexStmt) -> bool {
    let column = |n: &Node| match &n.node {
        Some(NodeEnum::IndexElem(e)) if !e.name.is_empty() => Some(e.name.clone()),
        Some(NodeEnum::IndexElem(e)) => Some(match e.expr.as_deref().and_then(|x| x.node.as_ref()) {
            Some(NodeEnum::FuncCall(f)) => super::pg::strings(&f.funcname).pop()?,
            _ => "expr".into(),
        }),
        _ => None,
    };
    let columns: Vec<String> = i.index_params.iter().chain(&i.index_including_params).filter_map(column).collect();
    let table = i.relation.as_ref().map(|r| r.relname.as_str()).unwrap_or_default();
    name.strip_prefix(&object_name(table, &columns.join("_"), "idx")).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
}

fn index_of(sql: &str) -> Option<(QName, Box<IndexStmt>)> {
    if !sql.starts_with("CREATE ") || !sql.contains("INDEX") {
        return None;
    }
    let Some(NodeEnum::IndexStmt(i)) = node(sql) else { return None };
    Some((QName::new(&qname(i.relation.as_ref()?).schema, &i.idxname), i))
}

/// What an index is, without its name and its table.
fn shape(i: &IndexStmt) -> Option<String> {
    let mut i = Box::new(i.clone());
    i.idxname = "i".into();
    i.table_space.clear();
    if i.access_method.is_empty() {
        i.access_method = "btree".into();
    }
    let r = i.relation.as_mut()?;
    (r.schemaname, r.relname, r.inh) = ("s".into(), "t".into(), true);
    NodeEnum::IndexStmt(i).deparse(DeparseOptions::default()).ok()
}

/// By name, with the index of the partitioned table that each is a piece of.
type Pieces = BTreeMap<QName, (QName, Box<IndexStmt>)>;

fn pieces(s: &Schema) -> Pieces {
    let of_table = || s.opaque.iter().filter(|o| matches!(o.kind.as_str(), "table" | "table-part"));
    let parent = |sql: &str| match node(sql)? {
        NodeEnum::CreateStmt(c) if c.partbound.is_some() => match c.inh_relations.first()?.node.as_ref()? {
            NodeEnum::RangeVar(p) => Some((qname(c.relation.as_ref()?), qname(p))),
            _ => None,
        },
        _ => None,
    };
    let parents: BTreeMap<QName, QName> = of_table().filter(|o| o.sql.contains("PARTITION OF")).filter_map(|o| parent(&o.sql)).collect();
    if parents.is_empty() {
        return BTreeMap::new();
    }
    let indexes: Vec<(QName, Box<IndexStmt>, QName, Option<String>)> = of_table().filter_map(|o| index_of(&o.sql)).filter_map(|(name, i)| Some((name, i.clone(), qname(i.relation.as_ref()?), shape(&i)))).collect();
    let mut out = BTreeMap::new();
    for (name, i, table, shape) in &indexes {
        let Some(above) = parents.get(table) else { continue };
        // One written `ON ONLY` its table takes only what is attached to it.
        let makes = |i: &IndexStmt| i.relation.as_ref().is_some_and(|r| r.inh);
        if let Some((whole, ..)) = indexes.iter().find(|(_, w, t, x)| t == above && makes(w) && x == shape && x.is_some()) {
            out.insert(name.clone(), (whole.clone(), i.clone()));
        }
    }
    out
}

/// The name of a piece counts only where both sides say one: PostgreSQL gives the others, and they are not read.
pub(super) fn names_on_both(project: &mut Schema, db: &mut Schema, base: [&mut Schema; 2]) {
    let (p, d) = (pieces(project), pieces(db));
    if p.is_empty() && d.is_empty() {
        return;
    }
    let there = |s: &Schema| -> BTreeSet<QName> { s.opaque.iter().filter(|o| o.kind == "table").filter_map(|o| o.name.clone()).collect() };
    // A table on one side only is shown as it is.
    let both: BTreeSet<QName> = there(project).intersection(&there(db)).cloned().collect();
    let table = |i: &IndexStmt| i.relation.as_ref().map(qname);
    let alone = |mine: &Pieces, other: &Pieces| -> Vec<QName> {
        let said = |q: &QName, whole: &QName, i: &IndexStmt| other.contains_key(q) || (!is_usual(&q.name, i) && other.values().any(|(w, x)| w == whole && table(x) == table(i)));
        mine.iter().filter(|(q, (whole, i))| table(i).is_some_and(|t| both.contains(&t)) && !said(q, whole, i)).map(|(q, _)| q.clone()).collect()
    };
    let gone: BTreeSet<QName> = alone(&p, &d).into_iter().chain(alone(&d, &p)).collect();
    if !gone.is_empty() {
        for s in [project, db].into_iter().chain(base) {
            s.opaque.retain(|o| o.kind != "table-part" || !index_of(&o.sql).is_some_and(|(q, _)| gone.contains(&q)));
        }
    }
}

/// Moves the index of a partitioned table after its pieces.
fn wholes_last<T>(made: &mut [T], sql: &dyn Fn(&T) -> &str, pieces: &Pieces) {
    let mut names: Vec<Option<QName>> = made.iter().map(|x| index_of(sql(x)).map(|(q, _)| q)).collect();
    let last = |names: &[Option<QName>], at: usize| {
        let whole = names[at].as_ref()?;
        (at + 1..names.len()).rev().find(|j| names[*j].as_ref().and_then(|n| pieces.get(n)).is_some_and(|(w, _)| w == whole))
    };
    // Each move goes one partition up: they end.
    while let Some((at, to)) = (0..names.len()).find_map(|at| last(&names, at).map(|to| (at, to))) {
        names[at..=to].rotate_left(1);
        made[at..=to].rotate_left(1);
    }
}

pub(super) fn script(s: &Schema, mut script: Vec<String>) -> Vec<String> {
    let pieces = pieces(s);
    if !pieces.is_empty() {
        wholes_last(&mut script, &|x| x, &pieces);
    }
    script
}

/// The plan, with the pieces before what they are pieces of. Where that is already there a new partition comes with
/// its piece, which only takes its name.
pub(super) fn plan(to: &Schema, mut steps: Vec<Step>) -> Vec<Step> {
    let pieces = pieces(to);
    let made: BTreeMap<QName, usize> = steps.iter().enumerate().filter_map(|(at, s)| Some((index_of(&s.sql)?.0, at))).collect();
    if !made.keys().any(|q| pieces.contains_key(q)) {
        return steps;
    }
    let mut named: Vec<QName> = vec![];
    // From the first partitions down: the piece of a piece is found by the new name of that.
    while let Some(next) = made.keys().find(|q| !named.contains(q) && pieces.get(q).is_some_and(|(whole, _)| !made.contains_key(whole) || named.contains(whole))) {
        named.push(next.clone());
    }
    let mut renames = vec![];
    for q in &named {
        let ((whole, i), step) = (&pieces[q], &steps[made[q]]);
        let Some(table) = i.relation.as_ref().map(qname) else { continue };
        let find = format!("SELECT i.indexrelid::regclass FROM pg_index i JOIN pg_inherits h ON h.inhrelid = i.indexrelid WHERE h.inhparent = {}::regclass AND i.indrelid = {}::regclass", literal(&quote_qname(whole)), literal(&quote_qname(&table)));
        let name = literal(&q.name);
        renames.push(Step { sql: format!("DO $$ BEGIN EXECUTE format('ALTER INDEX %s RENAME TO %I', ({find}), {name}); END $$;"), ..step.clone() });
    }
    if let Some(at) = named.iter().map(|q| made[q]).max() {
        steps.splice(at + 1..at + 1, renames);
        let mut at = 0..;
        let gone: BTreeSet<usize> = named.iter().map(|q| made[q]).collect();
        steps.retain(|_| at.next().is_some_and(|i| !gone.contains(&i)));
    }
    wholes_last(&mut steps, &|s| &s.sql, &pieces);
    steps
}
