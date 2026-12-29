//! An index of a partitioned table written one table at a time: `ON ONLY` the table, one on each partition,
//! and `ALTER INDEX … ATTACH PARTITION`. A partition made after the first already has its own index, so
//! PostgreSQL refuses the last.

use super::pg::qname;
use crate::model::*;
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
            gone.extend([Some(*at), indexes.remove(child).map(|i| i.at)].into_iter().flatten());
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
