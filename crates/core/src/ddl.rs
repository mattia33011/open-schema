//! Full creation script in dependency order (SPEC §4). Used by "DDL completo", apply on an empty
//! database and the Flyway baseline. The language of the dialect writes it.

use crate::model::*;
use std::collections::{BTreeMap, BTreeSet};

/// The whole schema as an ordered list of statements, each ending with `;`.
pub fn full_script(schema: &Schema) -> Result<Vec<String>, String> {
    Ok(schema.dialect.compare_language()?.full_script(schema))
}

/// Kahn's algorithm with a deterministic tie-break (smallest name first). `deps[n]` are the nodes
/// `n` must come after; unknown deps are ignored. When only cycles remain, the smallest remaining
/// node is released and reported in the second value.
pub(crate) fn topo<K: Ord + Clone>(deps: &BTreeMap<K, BTreeSet<K>>) -> (Vec<K>, BTreeSet<K>) {
    let mut waits: BTreeMap<&K, usize> = deps.iter().map(|(k, d)| (k, d.iter().filter(|x| deps.contains_key(x)).count())).collect();
    let mut users: BTreeMap<&K, Vec<&K>> = BTreeMap::new();
    deps.iter().for_each(|(k, d)| d.iter().for_each(|x| users.entry(x).or_default().push(k)));
    let mut ready: BTreeSet<&K> = waits.iter().filter(|(_, n)| **n == 0).map(|(k, _)| *k).collect();
    let mut order = vec![];
    let mut forced = BTreeSet::new();
    while let Some(next) = ready.pop_first().or_else(|| waits.keys().next().copied().inspect(|k| _ = forced.insert((*k).clone()))) {
        waits.remove(next);
        order.push(next.clone());
        for k in users.get(next).into_iter().flatten() {
            if let Some(n) = waits.get_mut(k) {
                *n -= 1;
                if *n == 0 {
                    ready.insert(k);
                }
            }
        }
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
