//! Constraints without a name in the database: the one they are read with comes from their table and columns, so it
//! changes when these are renamed.

use super::{comparable_foreign_key, priors, rename_column_in, rename_table_only};
use crate::model::*;
use crate::sql::CompareLanguage;

/// The project's tables under the names `db` still has, where a rename is declared and not done yet.
fn before_renames(project: &Schema, db: &Schema) -> Schema {
    let mut s = Schema { dialect: project.dialect, tables: project.tables.clone(), ..Schema::default() };
    for (q, t) in &project.tables {
        let old = priors(&t.annotations).map(|n| QName::new(&q.schema, n)).find(|o| db.tables.contains_key(o) && !project.tables.contains_key(o));
        let now = old.filter(|_| !db.tables.contains_key(q)).unwrap_or_else(|| q.clone());
        if now != *q {
            rename_table_only(&mut s, q, &now);
        }
        let Some(there) = db.tables.get(&now) else { continue };
        let has = |t: &Table, name: &str| t.columns.iter().any(|c| c.name == name);
        for c in t.columns.iter().filter(|c| !has(there, &c.name)) {
            if let Some(old) = priors(&c.annotations).find(|n| has(there, n) && !has(t, n)) {
                rename_column_in(&mut s, &now, &c.name, old);
            }
        }
    }
    s
}

/// Gives each constraint and foreign key of `db` whose name may not be written there the name of the same one in
/// the Project.
pub fn follow_names(project: &Schema, db: &mut Schema) {
    let Ok(lang) = db.dialect.compare_language() else { return };
    let may_be_unnamed = |names: Vec<&String>| names.into_iter().any(|n| lang.may_be_unnamed(n));
    if !db.tables.values().any(|t| may_be_unnamed(t.constraints.iter().map(|c| &c.name).chain(t.foreign_keys.iter().map(|f| &f.name)).collect())) {
        return;
    }
    let ours = before_renames(project, db);
    let texts = |s: &Schema, t: &Table| -> (Vec<String>, Vec<String>) {
        let k = lang.comparable_table(t, &lang.domains(s));
        let key = |f: &ForeignKey| lang.write_foreign_key(&t.name, &ForeignKey { name: String::new(), ..comparable_foreign_key(lang, s, f) });
        (k.constraints.iter().map(|c| lang.write_constraint(&Constraint { name: String::new(), ..c.clone() })).collect(), t.foreign_keys.iter().map(key).collect())
    };
    let theirs: Vec<_> = db.tables.values().map(|t| texts(db, t)).collect();
    for (t, (constraints, keys)) in db.tables.values_mut().zip(theirs) {
        let Some(p) = ours.tables.get(&t.name) else { continue };
        let (our_constraints, our_keys) = texts(&ours, p);
        let names = |p: &Table| p.constraints.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        let key_names = |p: &Table| p.foreign_keys.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let (new, new_keys) = (follow(lang, names(t), &constraints, names(p), &our_constraints), follow(lang, key_names(t), &keys, key_names(p), &our_keys));
        t.constraints.iter_mut().zip(new).for_each(|(c, n)| c.name = n);
        t.foreign_keys.iter_mut().zip(new_keys).for_each(|(f, n)| f.name = n);
    }
}

/// `names`, where one that the Project does not have becomes the one it gives to the same text, if it is free.
fn follow(lang: &dyn CompareLanguage, names: Vec<String>, texts: &[String], ours: Vec<String>, our_texts: &[String]) -> Vec<String> {
    let mut free: Vec<(&String, &String)> = ours.iter().zip(our_texts).filter(|(n, _)| !names.contains(n)).collect();
    let mut out = names.clone();
    for (name, text) in out.iter_mut().zip(texts).filter(|(n, _)| !ours.contains(n) && lang.may_be_unnamed(n)) {
        if let Some(i) = free.iter().position(|(_, t)| *t == text) {
            name.clone_from(free.remove(i).0);
        }
    }
    out
}
