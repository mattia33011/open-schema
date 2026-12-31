//! A `serial` column of the Project is an integer with a sequence in the database: there it is written as
//! the Project does before the two are compared.

use super::{priors, sequence_owners, Baseline};
use crate::model::*;
use std::collections::BTreeSet;

fn column<'a>(s: &'a Schema, q: &QName, name: &str) -> Option<&'a Column> {
    s.tables.get(q)?.columns.iter().find(|c| c.name == name)
}

/// The column of the Project that is `name` of the table `q` in the database, also under a new name.
fn in_project<'a>(project: &'a Schema, q: &QName, name: &str) -> Option<&'a Column> {
    let was = |t: &&Table| t.name.schema == q.schema && priors(&t.annotations).any(|n| n == q.name);
    let t = project.tables.get(q).or_else(|| project.tables.values().find(was))?;
    t.columns.iter().find(|c| c.name == name).or_else(|| t.columns.iter().find(|c| priors(&c.annotations).any(|n| n == name)))
}

/// Writes as `serial` the columns of `db` that are so in the Project, or in the baseline when the Project
/// changed them, and takes their sequences away. Returns a warning for each sequence with options of its own.
pub fn follow_serials(project: &Schema, base: Option<&Baseline>, db: &mut Schema) -> Vec<String> {
    let Ok(lang) = db.dialect.compare_language() else { return vec![] };
    let wanted = |q: &QName, c: &Column| match in_project(project, q, &c.name) {
        Some(p) if lang.is_serial(&p.data_type) => true,
        // It says which sequence it reads: compared as it is.
        Some(p) if p.default.as_ref().is_some_and(|d| d.contains("nextval")) => false,
        _ => base.and_then(|b| column(&b.db, q, &c.name)).is_some_and(|c| lang.is_serial(&c.data_type)),
    };
    let found: Vec<(QName, String)> = db.tables.values().flat_map(|t| t.columns.iter().filter(|c| c.default.is_some() && wanted(&t.name, c)).map(|c| (t.name.clone(), c.name.clone()))).collect();
    if found.is_empty() {
        return vec![];
    }
    let owners = sequence_owners(lang, db);
    let (mut gone, mut warnings) = (BTreeSet::new(), vec![]);
    for c in db.tables.values_mut().flat_map(|t| {
        let q = t.name.clone();
        t.columns.iter_mut().map(move |c| (q.clone(), c))
    }) {
        let (q, c) = c;
        if !found.contains(&(q.clone(), c.name.clone())) {
            continue;
        }
        let Some((short, sequence)) = lang.as_serial(&q, c, &|s| owners.get(s).cloned()) else { continue };
        let its = |o: &&Opaque| o.kind == "sequence" && o.name.as_ref() == Some(&sequence);
        let own = db.opaque.iter().filter(its).find(|o| !lang.is_comment(o));
        if own.is_some_and(|o| !lang.is_serial_sequence(o, &short.data_type)) {
            let column = &short.name;
            warnings.push(crate::tr!("{q}.{column}: la sequenza {sequence} ha opzioni che «serial» non ha, non confrontate", "{q}.{column}: the sequence {sequence} has options that “serial” does not have, not compared"));
        }
        if db.opaque.iter().filter(its).any(|o| lang.is_comment(o)) {
            let column = &short.name;
            warnings.push(crate::tr!("{q}.{column}: il commento della sequenza {sequence}, che «serial» crea, non è confrontato", "{q}.{column}: the comment of the sequence {sequence}, which “serial” creates, is not compared"));
        }
        *c = short;
        gone.insert(sequence);
    }
    db.opaque.retain(|o| {
        let sequence = o.name.as_ref().filter(|_| o.kind == "sequence").cloned().or_else(|| lang.read_sequence_owner(o).map(|(q, _)| q));
        sequence.is_none_or(|q| !gone.contains(&q))
    });
    warnings
}
