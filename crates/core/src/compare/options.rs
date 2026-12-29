//! Tables with options the model does not have (`fillfactor`, `STORAGE`, `INHERITS`…). The database is
//! read with them, so such a table is kept as text; a Project that has it as a normal table is compared
//! with the table without them, and the options are named in a warning.

use super::{priors, Baseline};
use crate::model::*;
use serde::{Deserialize, Serialize};

/// A table read as text, as it is without the options the model does not have.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlainTable {
    pub table: Table,
    pub options: Vec<String>,
}

/// Turns the tables that the Project (or the baseline, for one it removed) has as normal ones into
/// their plain form. Returns a warning for each.
pub fn follow_project(project: &Schema, base: Option<&Baseline>, db: &mut Schema, plain: &[PlainTable]) -> Vec<String> {
    let as_text = |q: &QName| project.opaque.iter().any(|o| o.kind == "table" && o.name.as_ref() == Some(q));
    let read = |db: &Schema, q: &QName| db.tables.contains_key(q) || db.opaque.iter().any(|o| o.kind == "table" && o.name.as_ref() == Some(q));
    let shape = |t: &Table| t.columns.iter().map(|c| (c.name.clone(), c.data_type.clone())).collect::<Vec<_>>();
    let mut warnings = vec![];
    for p in plain {
        let q = &p.table.name;
        let known = project.tables.contains_key(q) || base.is_some_and(|b| b.db.tables.contains_key(q));
        // One that changed name is still the table of the Project.
        let renamed = || {
            project.tables.values().filter(|t| t.name.schema == q.schema && !read(db, &t.name)).any(|t| priors(&t.annotations).any(|n| n == q.name) || shape(t) == shape(&p.table))
        };
        if as_text(q) || !(known || renamed()) {
            continue;
        }
        let of_table = |o: &Opaque| matches!(o.kind.as_str(), "table" | "table-part") && o.name.as_ref() == Some(q);
        let source = db.opaque.iter().find(|o| of_table(o)).and_then(|o| o.source.clone());
        db.opaque.retain(|o| !of_table(o));
        db.tables.insert(q.clone(), p.table.clone());
        db.table_sources.extend(source.map(|s| (q.clone(), s)));
        let options = p.options.join(", ");
        warnings.push(crate::tr!("{q}: opzioni nel database che il Progetto non ha, non confrontate: {options}", "{q}: options in the database that the Project does not have, not compared: {options}"));
    }
    // An index is in a tablespace of the database, which the Project may leave out.
    let Ok(lang) = db.dialect.language() else { return warnings };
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
