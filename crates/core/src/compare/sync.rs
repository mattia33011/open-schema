//! Sync (database → Project) and baseline updates after Sync and Applica (SPEC §5.2).

use super::{group_kind, rename_column_in, rename_table_in, rename_table_only, Baseline, Change, Comparison, ItemKey, Part};
use crate::model::*;
use crate::ops::ModelOp;
use crate::sql::write::terminate;
use crate::sql::CompareLanguage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One item of a schema, as stored in it.
#[derive(Clone, Debug, PartialEq)]
pub enum PartValue {
    Table(Table),
    Column(Column),
    Constraint(Constraint),
    ForeignKey(ForeignKey),
    Index(Index),
    Props { comment: Option<String>, owner: Option<String>, native_options: Vec<String> },
    Opaque(Vec<Opaque>),
}

/// Kind of the statements kept as text an item stands for (`None`: a table part).
fn object_kind(k: &ItemKey) -> Option<&str> {
    match &k.part {
        Part::Grants => Some("grant"),
        Part::Object { object } => Some(object),
        _ => None,
    }
}

/// Whether the item is a whole table or a view: what belongs to it comes and goes with it.
fn is_table(k: &ItemKey) -> bool {
    matches!(&k.part, Part::Table) || matches!(&k.part, Part::Object { object } if super::has_parts(object))
}

/// The parts of the table that are kept as text and compared one by one.
fn table_parts<'a>(s: &'a Schema, q: &'a QName) -> impl Iterator<Item = &'a Opaque> {
    let lang = s.dialect.compare_language().ok();
    s.opaque.iter().filter(move |o| o.name.as_ref() == Some(q) && lang.is_some_and(|l| l.table_part(o).is_some()))
}

fn drop_table_parts(s: &mut Schema, q: &QName) {
    let Ok(lang) = s.dialect.compare_language() else { return };
    s.opaque.retain(|o| o.name.as_ref() != Some(q) || lang.table_part(o).is_none());
}

fn matches_object(o: &Opaque, k: &ItemKey, kind: &str) -> bool {
    o.name.as_ref() == Some(&k.name) && group_kind(&o.kind) == kind
}

pub fn get_part(s: &Schema, k: &ItemKey) -> Option<PartValue> {
    if let Some(kind) = object_kind(k) {
        let v: Vec<Opaque> = s.opaque.iter().filter(|o| matches_object(o, k, kind)).cloned().collect();
        return (!v.is_empty()).then_some(PartValue::Opaque(v));
    }
    if let Part::TablePart { .. } = &k.part {
        let lang = s.dialect.compare_language().ok()?;
        let v: Vec<Opaque> = table_parts(s, &k.name).filter(|o| lang.table_part(o).as_ref() == Some(&k.part)).cloned().collect();
        return (!v.is_empty()).then_some(PartValue::Opaque(v));
    }
    let t = s.tables.get(&k.name)?;
    match &k.part {
        Part::Column { name } => t.columns.iter().find(|c| &c.name == name).cloned().map(PartValue::Column),
        Part::Constraint { name } => t.constraints.iter().find(|c| &c.name == name).cloned().map(PartValue::Constraint),
        Part::ForeignKey { name } => t.foreign_keys.iter().find(|c| &c.name == name).cloned().map(PartValue::ForeignKey),
        Part::Index { name } => t.indexes.iter().find(|c| &c.name == name).cloned().map(PartValue::Index),
        Part::Props => Some(PartValue::Props { comment: t.comment.clone(), owner: t.owner.clone(), native_options: t.native_options.clone() }),
        _ => Some(PartValue::Table(t.clone())),
    }
}

/// Replaces (or with `None` removes) one item. A part of a missing table creates the table empty.
pub fn set_part(s: &mut Schema, k: &ItemKey, v: Option<PartValue>) {
    if is_table(k) && v.is_none() {
        drop_table_parts(s, &k.name);
    }
    if let Part::TablePart { .. } = &k.part {
        let Ok(lang) = s.dialect.compare_language() else { return };
        s.opaque.retain(|o| o.name.as_ref() != Some(&k.name) || lang.table_part(o).as_ref() != Some(&k.part));
        if let Some(PartValue::Opaque(v)) = v {
            s.opaque.extend(v);
        }
        return;
    }
    if let Some(kind) = object_kind(k) {
        s.opaque.retain(|o| !matches_object(o, k, kind));
        if let Some(PartValue::Opaque(v)) = v {
            s.opaque.extend(v);
        }
        return;
    }
    if k.part == Part::Table {
        match v {
            Some(PartValue::Table(t)) => s.tables.insert(k.name.clone(), t),
            _ => s.tables.remove(&k.name),
        };
        return;
    }
    let t = s.tables.entry(k.name.clone()).or_insert_with(|| Table::new(k.name.clone()));
    fn put<T>(list: &mut Vec<T>, name: &str, n: impl Fn(&T) -> &str, v: Option<T>) {
        match (list.iter().position(|x| n(x) == name), v) {
            (Some(i), Some(v)) => list[i] = v,
            (Some(i), None) => {
                list.remove(i);
            }
            (None, Some(v)) => list.push(v),
            (None, None) => {}
        }
    }
    match (&k.part, v) {
        (Part::Column { name }, v) => put(&mut t.columns, name, |c| &c.name, v.and_then(|v| if let PartValue::Column(c) = v { Some(c) } else { None })),
        (Part::Constraint { name }, v) => put(&mut t.constraints, name, |c| &c.name, v.and_then(|v| if let PartValue::Constraint(c) = v { Some(c) } else { None })),
        (Part::ForeignKey { name }, v) => put(&mut t.foreign_keys, name, |c| &c.name, v.and_then(|v| if let PartValue::ForeignKey(c) = v { Some(c) } else { None })),
        (Part::Index { name }, v) => put(&mut t.indexes, name, |c| &c.name, v.and_then(|v| if let PartValue::Index(c) = v { Some(c) } else { None })),
        (Part::Props, Some(PartValue::Props { comment, owner, native_options })) => {
            t.comment = comment;
            t.owner = owner;
            t.native_options = native_options;
        }
        (Part::Props, _) => {
            t.comment = None;
            t.owner = None;
            t.native_options.clear();
        }
        _ => {}
    }
}

/// What the user chose in the Sync screen (change ids).
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncChoice {
    /// Take the database version into the Project.
    pub import: Vec<String>,
    /// Conflicts where the Project wins: they move to Applica.
    pub keep_project: Vec<String>,
    /// Guessed renames the user says are not renames: import as a removal and an addition.
    pub split: Vec<String>,
}

/// Tables first: the parts of a renamed one are of the table under its new name.
fn chosen<'a>(cmp: &'a Comparison, ids: &[String]) -> Vec<&'a Change> {
    let mut v: Vec<&Change> = cmp.changes.iter().filter(|c| ids.contains(&c.id)).collect();
    v.sort_by_key(|c| c.key.part != Part::Table);
    v
}

/// Old key of a renamed item.
fn old_key(c: &Change) -> Option<ItemKey> {
    // Only tables and columns are renamed.
    let r = c.rename.as_ref()?;
    Some(if c.key.part == Part::Table {
        ItemKey::new(r.old_table(&c.key.name), Part::Table)
    } else {
        ItemKey::new(c.key.name.clone(), Part::Column { name: r.from.clone() })
    })
}

/// `s` with the guessed rename of `c` done, the way the comparison saw it: keys, checks, indexes and the
/// foreign keys of other tables follow, and are not differences of their own.
fn rename_guessed(s: &mut Schema, c: &Change, old: &ItemKey) {
    match (&old.part, &c.key.part) {
        (Part::Column { name: from }, Part::Column { name }) => rename_column_in(s, &c.key.name, from, name),
        _ => rename_table_only(s, &old.name, &c.key.name),
    }
}

/// `s` with the renames declared in the Project (`@prior`) done, as the comparison saw it.
fn with_declared(s: &Schema, cmp: &Comparison) -> Schema {
    let mut s = s.clone();
    let declared = || cmp.changes.iter().filter(|c| c.rename.as_ref().is_some_and(|r| !r.proposed));
    for (c, old) in declared().filter(|c| c.key.part == Part::Table).filter_map(|c| old_key(c).map(|o| (c, o))) {
        rename_table_in(&mut s, &old.name, &c.key.name);
    }
    for c in declared() {
        if let (Part::Column { name }, Some(ItemKey { part: Part::Column { name: from }, .. })) = (&c.key.part, old_key(c)) {
            rename_column_in(&mut s, &c.key.name, &from, name);
        }
    }
    s
}

/// Copies what only the Project has from its version of a table (`from`) onto the database's (`to`),
/// part by part: annotations, and comments where the database has none (`comments` false).
fn keep_table(to: &mut Table, from: &Table, comments: bool) {
    to.annotations = from.annotations.clone();
    if !comments {
        to.comment = from.comment.clone();
    }
    for c in &mut to.columns {
        if let Some(x) = from.columns.iter().find(|x| x.name == c.name) {
            keep_column(c, x, comments);
        }
    }
    for c in &mut to.constraints {
        if let Some(x) = from.constraints.iter().find(|x| x.name == c.name) {
            c.annotations = x.annotations.clone();
        }
    }
    for c in &mut to.foreign_keys {
        if let Some(x) = from.foreign_keys.iter().find(|x| x.name == c.name) {
            c.annotations = x.annotations.clone();
        }
    }
    for c in &mut to.indexes {
        if let Some(x) = from.indexes.iter().find(|x| x.name == c.name) {
            c.annotations = x.annotations.clone();
        }
    }
}

fn keep_column(to: &mut Column, from: &Column, comments: bool) {
    to.annotations = from.annotations.clone();
    if !comments {
        to.comment = from.comment.clone();
    }
    // Where the database has no name to say, that of the Project stays.
    if to.not_null && to.not_null_name.is_none() {
        to.not_null_name = from.not_null_name.clone();
    }
}

/// As [`keep_table`], for one part of a table.
fn keep_part(to: &mut PartValue, from: PartValue, comments: bool) {
    match (to, from) {
        (PartValue::Column(a), PartValue::Column(b)) => keep_column(a, &b, comments),
        (PartValue::Constraint(a), PartValue::Constraint(b)) => a.annotations = b.annotations,
        (PartValue::ForeignKey(a), PartValue::ForeignKey(b)) => a.annotations = b.annotations,
        (PartValue::Index(a), PartValue::Index(b)) => a.annotations = b.annotations,
        (PartValue::Props { owner, comment, .. }, PartValue::Props { owner: mine, comment: kept, .. }) => {
            // An owner the Project does not manage stays unmanaged.
            if mine.is_none() {
                *owner = None;
            }
            if !comments {
                *comment = kept;
            }
        }
        _ => {}
    }
}

/// Whether the statement gives an owner to a sequence of the Project that states none: it stays unmanaged.
fn unmanaged_role(lang: &dyn CompareLanguage, project: &Schema, o: &Opaque) -> bool {
    let mut mine = project.opaque.iter().filter(|x| x.kind == "sequence" && x.kind == o.kind && x.name == o.name).peekable();
    mine.peek().is_some() && lang.read_role(o).is_some() && !mine.any(|x| lang.read_role(x).is_some())
}

/// The operations that import the chosen database items into the Project, for one undoable
/// `Session::apply`. `project` is the Project as loaded (annotations kept); `db` the prepared
/// database side the comparison used.
pub fn sync_ops(project: &Schema, db: &Schema, cmp: &Comparison, c: &SyncChoice) -> Result<Vec<ModelOp>, String> {
    let lang = db.dialect.compare_language()?;
    let comments = db.dialect.capabilities()?.comments;
    let db = &with_declared(db, cmp);
    let mut ops = vec![];
    // Written at the end, from `work`: a rename that comes later may still change them.
    let mut tables: BTreeSet<QName> = BTreeSet::new();
    let mut work = project.clone();
    let mut objects: BTreeMap<ItemKey, (String, String)> = BTreeMap::new();
    let mut parts: BTreeSet<(QName, String)> = BTreeSet::new();
    for ch in chosen(cmp, &c.import) {
        if ch.side == Side::Project {
            return Err(crate::tr!("{} è una modifica del Progetto: si porta nel database con Applica", "{} is a change of the Project: it goes to the database with Apply", ch.id));
        }
        let split = c.split.contains(&ch.id);
        if let Some(old) = old_key(ch) {
            if split {
                // Not a rename: the old item goes, the new one is imported as it is, and so are the
                // foreign keys that pointed at the old one.
                let before = work.clone();
                rename_guessed(&mut work, ch, &old);
                set_part(&mut work, &ch.key, None);
                tables.extend(work.tables.iter().filter(|(q, t)| before.tables.get(*q).is_some_and(|b| b != *t)).map(|(q, _)| q.clone()));
                tables.insert(old.name.clone());
            } else if ch.rename.as_ref().is_some_and(|r| r.proposed) {
                ops.push(match (&ch.key.part, &old.part) {
                    (Part::Column { name }, Part::Column { name: from }) => ModelOp::RenameColumn { table: ch.key.name.clone(), column: from.clone(), new_name: name.clone() },
                    _ => ModelOp::RenameTable { table: old.name.clone(), new_name: ch.key.name.clone() },
                });
                // `@prior` makes Applica rename it in the other environments too.
                let prior = |anns: &mut Vec<Annotation>, old: &str| {
                    let a = Annotation::new(format!("@prior {old}"));
                    if !anns.contains(&a) {
                        anns.insert(0, a);
                    }
                };
                rename_guessed(&mut work, ch, &old);
                if let Some(t) = work.tables.get_mut(&ch.key.name) {
                    match (&ch.key.part, &old.part) {
                        (Part::Column { name }, Part::Column { name: from }) => t.columns.iter_mut().filter(|c| c.name == *name).for_each(|c| prior(&mut c.annotations, from)),
                        _ => prior(&mut t.annotations, &old.name.name),
                    }
                }
            }
        }
        // A table that only one side has comes, or goes, with what belongs to it.
        if is_table(&ch.key) && (ch.project.is_none() || ch.db.is_none() || split) {
            parts.extend(table_parts(&work, &ch.key.name).chain(table_parts(db, &ch.key.name)).map(|o| (ch.key.name.clone(), o.kind.clone())));
            drop_table_parts(&mut work, &ch.key.name);
            work.opaque.extend(table_parts(db, &ch.key.name).cloned());
        }
        match &ch.key.part {
            Part::TablePart { object, .. } => {
                set_part(&mut work, &ch.key, get_part(db, &ch.key));
                parts.insert((ch.key.name.clone(), object.clone()));
            }
            Part::Grants | Part::Object { .. } => {
                let sql = match get_part(db, &ch.key) {
                    Some(PartValue::Opaque(v)) => v.iter().filter(|o| !unmanaged_role(lang, project, o)).map(|o| terminate(&o.sql)).collect::<Vec<_>>().join("\n\n"),
                    _ => String::new(),
                };
                let kind = object_kind(&ch.key).unwrap_or_default().to_string();
                objects.insert(ch.key.clone(), (kind, sql));
            }
            Part::Table => {
                let mut t = db.tables.get(&ch.key.name).cloned();
                if let (Some(t), Some(p)) = (t.as_mut(), work.tables.get(&ch.key.name)) {
                    keep_table(t, p, comments);
                }
                set_part(&mut work, &ch.key, t.map(PartValue::Table));
                tables.insert(ch.key.name.clone());
            }
            _ => {
                if !work.tables.contains_key(&ch.key.name) {
                    return Err(crate::tr!("{}: importa anche la tabella {} (o il suo rename)", "{}: also import the table {} (or its rename)", ch.id, ch.key.name));
                }
                let mut v = get_part(db, &ch.key);
                // What only the Project has stays on the part it already had.
                let mine = get_part(&work, &ch.key);
                if let (Some(v), Some(mine)) = (&mut v, mine) {
                    keep_part(v, mine, comments);
                }
                set_part(&mut work, &ch.key, v);
                tables.insert(ch.key.name.clone());
            }
        }
    }
    for q in tables {
        match (work.tables.remove(&q), project.tables.contains_key(&q) || ops.iter().any(|o| matches!(o, ModelOp::RenameTable { new_name, .. } if *new_name == q))) {
            (Some(t), true) => ops.push(ModelOp::SetTableSql { table: q, sql: lang.write_table(&t) }),
            (Some(t), false) => ops.push(ModelOp::CreateTable { table: t }),
            (None, true) => ops.push(ModelOp::DropTable { table: q }),
            (None, false) => {}
        }
    }
    for (k, (kind, sql)) in objects {
        ops.push(ModelOp::ReplaceObjects { kind, name: k.name, sql });
    }
    for (name, kind) in parts {
        let sql = work.opaque.iter().filter(|o| o.kind == kind && o.name.as_ref() == Some(&name)).map(|o| terminate(&o.sql)).collect::<Vec<_>>().join("\n\n");
        ops.push(ModelOp::ReplaceObjects { kind, name, sql });
    }
    Ok(ops)
}

use super::Side;

/// The objects that the plan created again with the words of the Project: the database gives them back in
/// new words, though nobody changed them. `ran`: the statements that were run.
pub fn follow_created_again(b: &mut Baseline, project: &Schema, db_after: &Schema, cmp: &Comparison, ran: &[&str]) {
    let changed: BTreeSet<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    for o in project.opaque.iter().filter(|o| ran.iter().any(|s| s.trim_end_matches(';') == o.sql.trim_end().trim_end_matches(';'))) {
        let Some(name) = o.name.clone() else { continue };
        let part = project.dialect.compare_language().ok().and_then(|l| l.table_part(o)).unwrap_or_else(|| Part::Object { object: o.kind.clone() });
        let k = ItemKey::new(name, part);
        if !changed.contains(&k.id()) {
            copy(&mut b.db, db_after, &k);
        }
    }
}

fn copy(into: &mut Schema, from: &Schema, k: &ItemKey) {
    // The rules of a view that both have are compared, and copied, one by one.
    let view = object_kind(k) == Some("view") && get_part(into, k).is_some() && get_part(from, k).is_some();
    set_part(into, k, get_part(from, k));
    if is_table(k) && !view {
        drop_table_parts(into, &k.name);
        into.opaque.extend(table_parts(from, &k.name).cloned());
    }
    // The owner of a sequence is stated apart, without a name.
    if let (Some("sequence"), Ok(lang)) = (object_kind(k), from.dialect.compare_language()) {
        let its = |o: &Opaque| lang.read_sequence_owner(o).is_some_and(|(q, _)| q == k.name);
        into.opaque.retain(|o| !its(o));
        into.opaque.extend(from.opaque.iter().filter(|o| its(o)).cloned());
    }
}

/// Baseline after a Sync. Created from the database the first time (items not imported then show
/// as Project changes, in Applica); then imported items take the database version on both sides,
/// and conflicts kept for the Project take it on the database side only.
/// The first baseline: the database on both sides, except objects only the database has, which
/// stay out so they keep showing as database additions (to import) instead of Project removals. What
/// may be the same stays out too: it keeps saying so until one of the two texts is chosen.
fn first_base(db: &Schema, cmp: &Comparison) -> Baseline {
    let mut b = Baseline { project: db.clone(), db: db.clone() };
    for c in cmp.changes.iter().filter(|c| c.maybe_same || (c.side == Side::TwoWay && c.project.is_none() && c.rename.is_none())) {
        set_part(&mut b.project, &c.key, None);
        set_part(&mut b.db, &c.key, None);
    }
    b
}

pub fn base_after_sync(base: Option<Baseline>, db: &Schema, cmp: &Comparison, c: &SyncChoice) -> Baseline {
    let db = &with_declared(db, cmp);
    let mut b = base.map(|b| Baseline { project: with_declared(&b.project, cmp), db: with_declared(&b.db, cmp) }).unwrap_or_else(|| first_base(db, cmp));
    for ch in chosen(cmp, &c.import) {
        if let Some(old) = old_key(ch) {
            for side in [&mut b.project, &mut b.db] {
                rename_guessed(side, ch, &old);
                set_part(side, &old, None);
            }
        }
        copy(&mut b.project, db, &ch.key);
        copy(&mut b.db, db, &ch.key);
    }
    for ch in chosen(cmp, &c.keep_project) {
        if let Some(old) = old_key(ch) {
            set_part(&mut b.db, &old, None);
        }
        copy(&mut b.db, db, &ch.key);
    }
    b
}

/// Baseline after a successful Applica: created from the database read after it the first time;
/// applied items take the Project's version and the database's, as read back.
pub fn base_after_apply(base: Option<Baseline>, project: &Schema, db_after: &Schema, cmp: &Comparison, applied: &[&Change]) -> Baseline {
    // The baseline keeps the Project as the comparison sees it: no annotations, one GRANT per role.
    let project = &super::prepare(project, true, &|r| r.to_string(), &|_| true, &|_| true);
    let mut b = base.unwrap_or_else(|| first_base(db_after, cmp));
    for ch in applied {
        match (old_key(ch), &ch.key.part) {
            // A rename moves the item: its other parts keep their own state (they may not be applied).
            (Some(old), Part::Table) => {
                for side in [&mut b.project, &mut b.db] {
                    rename_table_in(side, &old.name, &ch.key.name);
                }
            }
            (Some(ItemKey { part: Part::Column { name: from }, .. }), Part::Column { name }) => {
                for side in [&mut b.project, &mut b.db] {
                    rename_column_in(side, &ch.key.name, &from, name);
                }
                copy(&mut b.project, project, &ch.key);
                copy(&mut b.db, db_after, &ch.key);
            }
            _ => {
                copy(&mut b.project, project, &ch.key);
                copy(&mut b.db, db_after, &ch.key);
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(comment: &str) -> Table {
        let sql = format!("CREATE TABLE main.t (id int);\nCOMMENT ON TABLE main.t IS '{comment}';\nCOMMENT ON COLUMN main.t.id IS '{comment}';");
        crate::sql::Language::read(&crate::sql::postgres::Postgres, "t.sql", &sql).unwrap().0.tables.into_values().next().unwrap()
    }

    #[test]
    fn comments_of_the_project_stay_where_the_database_has_none() {
        let (mine, key) = (table("mine"), |part| ItemKey::new(QName::new("main", "t"), part));
        for (comments, kept) in [(false, "mine"), (true, "other")] {
            let mut t = table("other");
            keep_table(&mut t, &mine, comments);
            assert_eq!((t.comment.as_deref(), t.columns[0].comment.as_deref()), (Some(kept), Some(kept)));

            let side = |t: Table| Schema { tables: [(t.name.clone(), t)].into(), ..Schema::default() };
            let (project, mut db) = (side(mine.clone()), side(table("other")));
            for k in [key(Part::Props), key(Part::Column { name: "id".into() })] {
                let mut v = get_part(&db, &k).unwrap();
                keep_part(&mut v, get_part(&project, &k).unwrap(), comments);
                set_part(&mut db, &k, Some(v));
            }
            let t = &db.tables[&mine.name];
            assert_eq!((t.comment.as_deref(), t.columns[0].comment.as_deref()), (Some(kept), Some(kept)));
        }
    }
}
