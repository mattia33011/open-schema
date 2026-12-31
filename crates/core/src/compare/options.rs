//! Tables with options the model does not have (`fillfactor`, `STORAGE`, `INHERITS`…). The database is
//! read with them, so such a table is kept as text; a Project that has it as a normal table is compared
//! with the table without them, and the options are named in a warning. So is a partition that the Project
//! creates as a normal table and attaches.

use super::{priors, Baseline};
use crate::sql::constants::instant;
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A table read as text, as it is without the options the model does not have.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlainTable {
    pub table: Table,
    pub options: Vec<String>,
    /// Of a partition: how it is attached.
    #[serde(default)]
    pub attached: Option<Attached>,
}

/// What makes a normal table a partition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attached {
    /// `ALTER TABLE … ATTACH PARTITION …`.
    pub statement: String,
    /// The names of the keys and indexes that belong to those of its parent: `ATTACH` makes the ones it does not have.
    pub from_parent: Vec<String>,
    /// Whether its bounds are instants (`timestamptz`), which can be written with any offset.
    #[serde(default)]
    pub instants: bool,
    /// Of a partition that is text also when it is a table by itself, as one with partitions of its own: its
    /// statements then, with the name of the keys that belong to those of its parent.
    #[serde(default)]
    pub text: Vec<(Option<String>, Opaque)>,
}

/// The statement with its instants in one form.
fn with_instants(sql: &str) -> String {
    sql.split('\'').enumerate().map(|(i, s)| instant(s).filter(|_| i % 2 == 1).map_or_else(|| s.to_string(), |n| n.to_string())).collect::<Vec<_>>().join("'")
}

/// Leaves out of the table what `ATTACH` made and the Project does not say.
fn before_attach(t: &mut Table, stated: &Table, a: &Attached) {
    let has = |n: &String| stated.constraints.iter().any(|c| c.name == *n) || stated.foreign_keys.iter().any(|f| f.name == *n) || stated.indexes.iter().any(|i| i.name == *n);
    let made = |n: &String| a.from_parent.contains(n) && !has(n);
    let of = |name: &str| stated.columns.iter().find(|c| c.name == name);
    for c in t.constraints.iter().filter(|c| made(&c.name)) {
        if let ConstraintKind::PrimaryKey { columns } = &c.kind {
            t.columns.iter_mut().filter(|c| columns.contains(&c.name)).for_each(|c| c.not_null &= of(&c.name).is_none_or(|s| s.not_null));
        }
    }
    t.constraints.retain(|c| !made(&c.name));
    t.foreign_keys.retain(|f| !made(&f.name));
    t.indexes.retain(|i| !made(&i.name));
    // From 17 an identity column of the parent is one of its partitions too.
    for c in t.columns.iter_mut().filter(|c| of(&c.name).is_some_and(|s| s.identity.is_none())) {
        c.identity = None;
    }
}

/// Turns the tables that the Project (or the baseline, for one it removed) has as normal ones into
/// their plain form. Returns a warning for each.
pub fn follow_project(project: &Schema, base: Option<&Baseline>, db: &mut Schema, plain: &[PlainTable]) -> Vec<String> {
    let as_text = |q: &QName| project.opaque.iter().any(|o| o.kind == "table" && o.name.as_ref() == Some(q));
    let read = |db: &Schema, q: &QName| db.tables.contains_key(q) || db.opaque.iter().any(|o| o.kind == "table" && o.name.as_ref() == Some(q));
    let of_table = |o: &Opaque, q: &QName| matches!(o.kind.as_str(), "table" | "table-part") && o.name.as_ref() == Some(q);
    let shape = |t: &Table| t.columns.iter().map(|c| (c.name.clone(), c.data_type.clone())).collect::<Vec<_>>();
    let lang = db.dialect.compare_language();
    let normal = |sql: &str| lang.as_ref().map(|l| l.comparable_statement(sql)).unwrap_or_default();
    let attaches: BTreeSet<String> = project.opaque.iter().filter(|o| o.name.is_none() && o.sql.contains("ATTACH")).map(|o| normal(&o.sql)).collect();
    let mut warnings = vec![];
    for p in plain {
        let q = &p.table.name;
        // The index of a partition that is a piece of its parent's: only the Project can say that its name counts.
        if let (Some(a), true, Ok(lang)) = (&p.attached, as_text(q), &lang) {
            let named: BTreeSet<String> = project.opaque.iter().filter(|o| of_table(o, q)).filter_map(|o| lang.index_name(&o.sql)).collect();
            db.opaque.retain(|o| !of_table(o, q) || lang.index_name(&o.sql).is_none_or(|n| !a.from_parent.contains(&n) || named.contains(&n)));
        }
        let known = project.tables.contains_key(q) || base.is_some_and(|b| b.db.tables.contains_key(q));
        // One that changed name is still the table of the Project.
        let renamed = || {
            project.tables.values().filter(|t| t.name.schema == q.schema && !read(db, &t.name)).any(|t| priors(&t.annotations).any(|n| n == q.name) || shape(t) == shape(&p.table))
        };
        // The Project makes a partition in two ways: only one is a table by itself.
        let stated = |a: &Attached| attaches.contains(&normal(&a.statement)) || (a.instants && attaches.iter().any(|x| with_instants(x) == with_instants(&normal(&a.statement))));
        let apart = |a: &Attached| if project.tables.contains_key(q) { stated(a) } else { known };
        if let Some(a) = p.attached.as_ref().filter(|a| !a.text.is_empty()) {
            if as_text(q) && stated(a) {
                let source = db.opaque.iter().find(|o| of_table(o, q)).and_then(|o| o.source.clone());
                let says = |name: &String| project.opaque.iter().any(|o| of_table(o, q) && o.sql.contains(name.as_str()));
                db.opaque.retain(|o| !of_table(o, q));
                db.opaque.extend(a.text.iter().filter(|(name, _)| name.as_ref().is_none_or(says)).map(|(_, o)| Opaque { source: source.clone(), ..o.clone() }));
            }
            continue;
        }
        if p.attached.as_ref().is_some_and(|a| !apart(a)) {
            continue;
        }
        if as_text(q) || !(known || renamed()) {
            continue;
        }
        let source = db.opaque.iter().find(|o| of_table(o, q)).and_then(|o| o.source.clone());
        db.opaque.retain(|o| !of_table(o, q));
        let mut table = p.table.clone();
        if let (Some(a), Some(stated)) = (&p.attached, project.tables.get(q).or_else(|| base.and_then(|b| b.db.tables.get(q)))) {
            before_attach(&mut table, stated, a);
        }
        db.tables.insert(q.clone(), table);
        db.table_sources.extend(source.map(|s| (q.clone(), s)));
        if p.options.is_empty() {
            continue;
        }
        let options = p.options.join(", ");
        warnings.push(crate::tr!("{q}: opzioni nel database che il Progetto non ha, non confrontate: {options}", "{q}: options in the database that the Project does not have, not compared: {options}"));
    }
    // An index is in a tablespace of the database, which the Project may leave out.
    let Ok(lang) = db.dialect.compare_language() else { return warnings };
    for t in db.tables.values_mut() {
        let stated = [project.tables.get(&t.name), base.and_then(|b| b.db.tables.get(&t.name))];
        for i in &mut t.indexes {
            let Some(known) = stated.iter().flatten().find_map(|t| t.indexes.iter().find(|x| x.name == i.name)) else { continue };
            if let (Some((without, place)), None) = (lang.index_place(&i.definition), lang.index_place(&known.definition)) {
                i.definition = without;
                warnings.push(crate::tr!("{q}: opzioni nel database che il Progetto non ha, non confrontate: {options}", "{q}: options in the database that the Project does not have, not compared: {options}", q = t.name, options = format!("{} {place}", i.name)));
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instant_has_many_offsets() {
        for (a, b) in [("2022-04-01 01:00:00+01", "2022-04-01 00:00:00+00"), ("2024-02-29 23:00:00-02", "2024-03-01 01:00:00+00"), ("2023-01-01 00:00:00+05:30", "2022-12-31 18:30:00+00")] {
            assert!(instant(a).is_some() && instant(a) == instant(b), "{a} {b}");
        }
        assert_ne!(instant("2022-04-01 01:00:00+01"), instant("2022-04-01 01:00:00+00"));
        for s in ["2022-04-01", "2022-04-01 01:00:00", "2022-04-01 01:00:00 Europe/Rome", "2022-13-01 01:00:00+00", "x 1+1", "2022-04-01 01:00:00+01:00:00", "infinity"] {
            assert_eq!(instant(s), None, "{s}");
        }
        assert_eq!(with_instants("FROM ('2022-04-01 01:00:00+01') TO (MAXVALUE)"), with_instants("FROM ('2022-04-01 00:00:00+00') TO (MAXVALUE)"));
    }
}
