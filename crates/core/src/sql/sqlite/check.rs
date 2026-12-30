//! What SQLite refuses in tables that read well.

use super::names::{names_in, with_expr};
use super::read::AUTOINCREMENT;
use crate::model::*;
use std::collections::{BTreeMap, BTreeSet};

/// The types of a `STRICT` table.
const STRICT: [&str; 6] = ["INT", "INTEGER", "REAL", "TEXT", "BLOB", "ANY"];

fn has(options: &[String], option: &str) -> bool {
    options.iter().any(|o| o.eq_ignore_ascii_case(option))
}

/// One message for each thing SQLite would refuse, always the same for the same thing.
pub fn refused(tables: &BTreeMap<QName, Table>, texts: &[Opaque]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut taken = BTreeSet::new();
    let views = texts.iter().filter(|o| o.kind == "view" || o.kind == "table").filter_map(|o| Some(o.name.as_ref()?.name.as_str()));
    let indexes = tables.values().flat_map(|t| &t.indexes).map(|i| i.name.as_str());
    for name in tables.keys().map(|q| q.name.as_str()).chain(views).chain(indexes) {
        let name = name.to_ascii_lowercase();
        if name.starts_with("sqlite_") {
            out.insert(crate::tr!("{name}: i nomi che iniziano con sqlite_ sono riservati a SQLite", "{name}: names that start with sqlite_ are reserved for SQLite"));
        }
        if !taken.insert(name.clone()) {
            out.insert(crate::tr!("Il nome {} è già usato", "The name {} is already used", name));
        }
    }
    tables.values().for_each(|t| table(t, &mut out));
    out
}

fn table(t: &Table, out: &mut BTreeSet<String>) {
    let name = &t.name.name;
    let mut columns = BTreeSet::new();
    for c in &t.columns {
        let column = format!("{name}.{}", c.name);
        if !columns.insert(c.name.to_ascii_lowercase()) {
            out.insert(crate::tr!("La colonna {} esiste già", "The column {} already exists", column));
        }
        if has(&t.native_options, "STRICT") && !STRICT.iter().any(|s| c.data_type.eq_ignore_ascii_case(s)) {
            out.insert(crate::tr!("{column}: in una tabella STRICT il tipo può essere solo {}", "{column}: in a STRICT table the type can only be {}", STRICT.join(", ")));
        }
        // One name alone is a text for SQLite.
        let varies = |d: &String| with_expr(d, |tokens| tokens.len() > 1 && !names_in(&tokens).is_empty() || tokens.iter().any(|t| t.is("SELECT"))).unwrap_or(false);
        if c.default.as_ref().is_some_and(varies) {
            out.insert(crate::tr!("{column}: il valore predefinito non può usare colonne o SELECT; un testo va tra apici singoli", "{column}: the default value cannot use columns or SELECT; a text goes between single quotes"));
        }
    }
    if t.columns.iter().all(|c| c.generated.is_some()) {
        out.insert(crate::tr!("{name}: serve almeno una colonna non calcolata", "{name}: at least one column must not be generated"));
    }
    let keys: Vec<(&Constraint, &Vec<String>)> = t.constraints.iter().filter_map(|c| if let ConstraintKind::PrimaryKey { columns } = &c.kind { Some((c, columns)) } else { None }).collect();
    let rowid = !has(&t.native_options, "WITHOUT ROWID");
    if !rowid && keys.is_empty() {
        out.insert(crate::tr!("{name}: una tabella WITHOUT ROWID ha bisogno della chiave primaria", "{name}: a WITHOUT ROWID table needs its primary key"));
    }
    for (key, columns) in keys {
        let of: Vec<&Column> = t.columns.iter().filter(|c| columns.iter().any(|k| k.eq_ignore_ascii_case(&c.name))).collect();
        if of.iter().any(|c| c.generated.is_some()) {
            out.insert(crate::tr!("{name}: una colonna calcolata non può essere nella chiave primaria", "{name}: a generated column cannot be in the primary key"));
        }
        let counts = matches!(of.as_slice(), [c] if c.data_type.eq_ignore_ascii_case("INTEGER"));
        if has(&key.native_options, AUTOINCREMENT) && !(rowid && counts) {
            out.insert(crate::tr!("{name}: AUTOINCREMENT vuole una chiave primaria di una sola colonna INTEGER", "{name}: AUTOINCREMENT needs a primary key of one INTEGER column"));
        }
    }
}
