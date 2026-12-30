//! The statements that bring a SQLite database to a schema, for what SQLite changes in place. What it can only do
//! with a new table and a copy of the rows is left out, with the reason.

use super::compare::uses_name;
use super::names::quote;
use super::read::made_name;
use super::tokens::is_one_value;
use super::write::{column_line, constraint_line, foreign_key_line, write_opaque, write_table};
use super::Sqlite;
use crate::compare::sync::{get_part, set_part};
use crate::compare::{parts, rename_column_in, rename_table_in, ItemKey, Part};
use crate::lang::pick;
use crate::model::*;
use crate::plan::{Impact, Phase, Plan, Renames, Step};
use crate::sql::language::Domains;
use crate::sql::{CompareLanguage, Language};
use std::collections::{BTreeMap, BTreeSet};

/// The first version that adds and removes checks and `NOT NULL`, and removes foreign keys, in place.
const CONSTRAINTS: (u32, u32) = (3, 53);

fn since(version: Option<&str>, first: (u32, u32)) -> bool {
    let mut n = version.unwrap_or_default().split('.').map(|n| n.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0)) >= first
}

fn rebuild() -> String {
    pick("SQLite deve ricostruire la tabella per questa modifica: questa versione non lo fa ancora", "SQLite has to rebuild the table for this change: this version does not do it yet").into()
}

fn as_text() -> String {
    pick("Una tabella tenuta come testo, come quelle virtuali, si può solo creare o eliminare", "A table kept as text, such as a virtual one, can only be created or dropped").into()
}

fn depends_on(column: &str) -> String {
    crate::tr!("Serve la colonna {column}, che resta fuori", "It needs the column {column}, which is left out")
}

/// Whether the rows already there can take this default: SQLite wants a value, not something to calculate.
fn is_constant(default: &str) -> bool {
    is_one_value(default) && !default.to_ascii_uppercase().starts_with("CURRENT_")
}

fn no_default(c: &Column) -> bool {
    c.default.as_deref().is_none_or(|d| d.eq_ignore_ascii_case("NULL"))
}

/// The foreign key written with a new column of its own: SQLite adds none to a column that is there.
fn own_key<'a>(t: &'a Table, column: &str) -> Option<&'a ForeignKey> {
    t.foreign_keys.iter().find(|f| f.columns == [column])
}

/// Why a part of a table cannot become what it is in `to`. `left_out`: the new columns that are not added.
fn problem(part: &Part, now: &Table, to: &Table, newer: bool, left_out: &[String]) -> Option<String> {
    let needs = |uses: &dyn Fn(&str) -> bool| left_out.iter().find(|c| uses(c)).map(|c| depends_on(c));
    let was = |name: &str| now.columns.iter().find(|c| c.name == name);
    match part {
        Part::Column { name } => match (was(name), to.columns.iter().find(|c| &c.name == name)) {
            (None, Some(c)) => {
                let made = c.generated.as_ref();
                if made.is_some_and(|g| g.stored) || c.default.as_deref().is_some_and(|d| !is_constant(d)) {
                    return Some(rebuild());
                }
                needs(&|x| made.is_some_and(|g| Sqlite.expr_uses_column(&g.expr, x)))
            }
            (Some(_), None) => {
                let used = to.constraints.iter().any(|c| match &c.kind {
                    ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns, .. } => columns.contains(name),
                    ConstraintKind::Check { expr } => Sqlite.expr_uses_column(expr, name),
                });
                let generated = to.columns.iter().filter_map(|c| c.generated.as_ref()).any(|g| Sqlite.expr_uses_column(&g.expr, name));
                (used || generated || to.foreign_keys.iter().any(|f| f.columns.contains(name))).then(rebuild)
            }
            (Some(a), Some(b)) => {
                let same = Column { not_null: a.not_null, native_options: a.native_options.clone(), ..b.clone() };
                let one = |c: &Column| parts(&Sqlite, &Schema::default(), &Domains::new(), &Table { columns: vec![c.clone()], ..Table::new(now.name.clone()) }, false).remove(part).map(|t| t.norm);
                (!newer || a.not_null == b.not_null || one(a) != one(&same)).then(rebuild)
            }
            _ => None,
        },
        Part::Constraint { name } => {
            let find = |t: &Table| t.constraints.iter().find(|c| &c.name == name).cloned();
            let (a, b) = (find(now), find(to));
            let checks = [&a, &b].into_iter().flatten().all(|c| matches!(c.kind, ConstraintKind::Check { .. }));
            if !newer || !checks || (a.is_some() && Sqlite.may_be_unnamed(name)) {
                return Some(rebuild());
            }
            needs(&|x| matches!(&b, Some(Constraint { kind: ConstraintKind::Check { expr }, .. }) if Sqlite.expr_uses_column(expr, x)))
        }
        Part::ForeignKey { name } => {
            let had = now.foreign_keys.iter().any(|f| &f.name == name);
            let Some(f) = to.foreign_keys.iter().find(|f| &f.name == name) else {
                return (!newer || Sqlite.may_be_unnamed(name)).then(rebuild);
            };
            let column = to.columns.iter().find(|c| f.columns == [c.name.as_str()] && was(&c.name).is_none());
            let alone = column.is_some_and(|c| no_default(c) && own_key(to, &c.name) == Some(f));
            (had || !alone).then(rebuild)
        }
        Part::Index { name } => {
            let index = to.indexes.iter().find(|i| &i.name == name);
            needs(&|x| index.is_some_and(|i| Sqlite.index_uses_column(&i.definition, x)))
        }
        _ => Some(rebuild()),
    }
}

/// The objects kept as text by kind and name; an index of a table kept as text goes with it.
fn objects(s: &Schema) -> BTreeMap<(&str, &QName), Vec<&Opaque>> {
    let mut all: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for o in &s.opaque {
        if let Some(q) = &o.name {
            all.entry((if o.kind == "table-part" { "table" } else { o.kind.as_str() }, q)).or_default().push(o);
        }
    }
    all
}

fn object_key(kind: &str, name: &QName) -> ItemKey {
    ItemKey::new(name.clone(), Part::Object { object: kind.into() })
}

fn texts(v: Option<&Vec<&Opaque>>) -> BTreeSet<String> {
    v.into_iter().flatten().map(|o| Sqlite.comparable_statement(&o.sql)).collect()
}

fn step(sql: String, key: &ItemKey) -> Step {
    Step { sql, item: Some(key.id()), destructive: false, note: None, phase: Phase::Inside, restores: false, impact: None }
}

fn text_step(o: &Opaque, key: &ItemKey) -> Step {
    step(write_opaque(&Opaque { annotations: vec![], ..o.clone() }).trim_end().into(), key)
}

fn destructive(s: Step, note: &str, count: String, message: &str) -> Step {
    Step { destructive: true, note: Some(note.into()), impact: Some(Impact { sql: count, message: message.into() }), ..s }
}

/// The database as it is after the renames.
fn renamed(from: &Schema, renames: &Renames) -> Schema {
    let mut now = from.clone();
    renames.tables.iter().for_each(|(a, b)| rename_table_in(&mut now, a, b));
    renames.columns.iter().for_each(|(t, a, b)| rename_column_in(&mut now, t, a, b));
    now
}

/// Takes out of `to` what cannot be done in place, and says why.
pub fn leave_out(from: &Schema, to: &mut Schema, project: &Schema, renames: &Renames, version: Option<&str>) -> Vec<(String, String)> {
    let (now, newer) = (&renamed(from, renames), since(version, CONSTRAINTS));
    let mut excluded = vec![];
    let mut keep = |to: &mut Schema, key: ItemKey, why: String| {
        set_part(to, &key, get_part(now, &key));
        if !excluded.iter().any(|(id, _)| *id == key.id()) {
            excluded.push((key.id(), why));
        }
    };
    let mut missing: Vec<(QName, Vec<String>)> = vec![];
    for (q, was) in &now.tables {
        let before = parts(&Sqlite, now, &Domains::new(), was, false);
        // Some were left out before: a rename that is only guessed, or a column that was not chosen.
        let has = |t: Option<&Table>, c: &str| t.is_some_and(|t| t.columns.iter().any(|x| x.name == c));
        let ours = project.tables.get(q).into_iter().flat_map(|t| &t.columns);
        let mut left_out: Vec<String> = ours.filter(|c| !has(to.tables.get(q), &c.name) && !has(Some(was), &c.name)).map(|c| c.name.clone()).collect();
        // What is left out may be needed by something already looked at.
        while let Some(t) = to.tables.get(q) {
            let after = parts(&Sqlite, to, &Domains::new(), t, false);
            let changed = before.keys().chain(after.keys()).filter(|p| before.get(p).map(|t| &t.norm) != after.get(p).map(|t| &t.norm));
            let Some((part, why)) = changed.filter_map(|p| Some((p.clone(), problem(p, was, t, newer, &left_out)?))).next() else { break };
            if let Part::Column { name } = &part
                && !before.contains_key(&part)
            {
                left_out.push(name.clone());
            }
            keep(to, ItemKey::new(q.clone(), part), why);
        }
        if !left_out.is_empty() {
            missing.push((q.clone(), left_out));
        }
    }
    let gone: Vec<QName> = now.tables.keys().filter(|q| !to.tables.contains_key(q)).cloned().collect();
    for q in gone {
        let user = to.tables.values().find_map(|t| t.foreign_keys.iter().find(|f| f.ref_table == q).map(|f| (t.name.clone(), f.name.clone())));
        if let Some((t, f)) = user {
            keep(to, ItemKey::new(q, Part::Table), crate::tr!("La chiave esterna {f} di {t} la usa ancora", "The foreign key {f} of {t} still uses it"));
        }
    }
    let (had, wanted) = (objects(now), to.clone());
    for ((kind, q), v) in objects(&wanted) {
        let old = had.get(&(kind, q));
        if texts(old) == texts(Some(&v)) {
            continue;
        }
        if kind == "table" && old.is_some() {
            keep(to, object_key(kind, q), as_text());
            continue;
        }
        let needed = missing.iter().filter(|(t, _)| v.iter().any(|o| Sqlite.facts(&o.sql).relations.iter().chain([q]).any(|r| Sqlite.same_name(r, t))));
        if let Some(c) = needed.flat_map(|(_, columns)| columns).find(|c| v.iter().any(|o| uses_name(&o.sql, c))) {
            keep(to, object_key(kind, q), depends_on(c));
        }
    }
    // What stays as it was, while the Project has it another way, may read what goes away.
    let (stay, ours) = (to.clone(), objects(project));
    for ((_, by), v) in objects(&stay).into_iter().filter(|(k, v)| had.contains_key(k) && texts(Some(v)) == texts(had.get(k)) && texts(Some(v)) != texts(ours.get(k))) {
        let reads = |t: &QName| v.iter().any(|o| Sqlite.facts(&o.sql).relations.iter().chain([by]).any(|r| Sqlite.same_name(r, t)));
        for t in now.tables.values().filter(|t| reads(&t.name)) {
            let why = || crate::tr!("{by} la usa ancora", "{by} still uses it");
            let Some(new) = stay.tables.get(&t.name) else {
                keep(to, ItemKey::new(t.name.clone(), Part::Table), why());
                continue;
            };
            let gone = t.columns.iter().filter(|c| !new.columns.iter().any(|x| x.name == c.name));
            for c in gone.filter(|c| v.iter().any(|o| uses_name(&o.sql, &c.name))) {
                keep(to, ItemKey::new(t.name.clone(), Part::Column { name: c.name.clone() }), why());
            }
        }
    }
    excluded
}

/// The tables to drop, each before the ones it refers to.
fn children_first<'a>(tables: Vec<&'a Table>) -> Vec<&'a Table> {
    let (mut left, mut out) = (tables, vec![]);
    while !left.is_empty() {
        let free = left.iter().position(|t| !left.iter().any(|o| o.name != t.name && o.foreign_keys.iter().any(|f| f.ref_table == t.name)));
        out.push(left.remove(free.unwrap_or(0)));
    }
    out
}

/// `to` has nothing that cannot be done in place: see [`leave_out`].
pub fn migrate(from: &Schema, to: &Schema, renames: &Renames) -> Plan {
    let now = renamed(from, renames);
    // The names of today, for what is counted before anything runs.
    let old_table = |q: &QName| quote(&renames.tables.iter().find(|(_, new)| new == q).map_or(q, |(old, _)| old).name);
    let old_column = |q: &QName, c: &str| quote(renames.columns.iter().find(|(t, _, new)| t == q && new == c).map_or(c, |(_, old, _)| old));

    let mut steps = vec![];
    let (had, wanted) = (objects(&now), objects(to));
    // Triggers go before what they are on, and come back after everything they name.
    let remade: BTreeSet<&QName> = had.iter().filter(|((k, q), v)| *k == "view" && texts(Some(v)) != texts(wanted.get(&(*k, *q)))).map(|((_, q), _)| *q).collect();
    let changes = |a: &BTreeMap<(&str, &QName), Vec<&Opaque>>, b: &BTreeMap<(&str, &QName), Vec<&Opaque>>, kind: &str| -> Vec<(Opaque, ItemKey)> {
        let of = a.iter().filter(|((k, _), _)| *k == kind).flat_map(|((k, q), v)| v.iter().map(move |o| (*k, *q, *o)));
        of.filter(|(k, q, o)| (kind == "trigger" && remade.contains(q)) || !texts(b.get(&(*k, *q))).contains(&Sqlite.comparable_statement(&o.sql))).map(|(k, q, o)| (o.clone(), object_key(k, q))).collect()
    };
    for kind in ["trigger", "view"] {
        for (o, key) in changes(&had, &wanted, kind) {
            if let Some(name) = made_name(&o.sql) {
                steps.push(step(format!("DROP {} {};", kind.to_ascii_uppercase(), quote(&name)), &key));
            }
        }
    }
    let drop_table = |q: &QName, key: &ItemKey| {
        let sql = step(format!("DROP TABLE {};", quote(&q.name)), key);
        destructive(sql, pick("Elimina la tabella e tutti i suoi dati", "Drops the table and all its data"), format!("SELECT count(*) FROM {}", quote(&q.name)), pick("Elimina {n} righe", "Deletes {n} rows"))
    };
    for (_, q) in had.keys().filter(|k| k.0 == "table" && !wanted.contains_key(k)) {
        steps.push(drop_table(q, &object_key("table", q)));
    }
    let same_index = |t: &Table, i: &Index| t.indexes.iter().any(|x| x.name == i.name && Sqlite.comparable_statement(&x.definition) == Sqlite.comparable_statement(&i.definition));
    let index_key = |t: &Table, i: &Index| ItemKey::new(t.name.clone(), Part::Index { name: i.name.clone() });
    for (t, new) in now.tables.values().filter_map(|t| Some((t, to.tables.get(&t.name)?))) {
        for i in t.indexes.iter().filter(|i| !same_index(new, i)) {
            steps.push(step(format!("DROP INDEX {};", quote(&i.name)), &index_key(t, i)));
        }
    }
    for t in children_first(now.tables.values().filter(|t| !to.tables.contains_key(&t.name)).collect()) {
        steps.push(drop_table(&t.name, &ItemKey::new(t.name.clone(), Part::Table)));
    }

    for (a, b) in &renames.tables {
        let key = ItemKey::new(b.clone(), Part::Table);
        let mut rename = |a: &str, b: &str| steps.push(step(format!("ALTER TABLE {} RENAME TO {};", quote(a), quote(b)), &key));
        // SQLite finds the name taken, by the table itself, when only the case of its letters changes.
        if Sqlite.same_name(a, b) {
            let between = format!("{}_renamed", b.name);
            rename(&a.name, &between);
            rename(&between, &b.name);
        } else {
            rename(&a.name, &b.name);
        }
    }
    for (t, a, b) in &renames.columns {
        let key = ItemKey::new(t.clone(), Part::Column { name: b.clone() });
        steps.push(step(format!("ALTER TABLE {} RENAME COLUMN {} TO {};", quote(&t.name), quote(a), quote(b)), &key));
    }

    for (was, t) in now.tables.values().filter_map(|t| Some((t, to.tables.get(&t.name)?))) {
        let alter = |sql: String, part: Part| step(format!("ALTER TABLE {} {sql};", quote(&t.name.name)), &ItemKey::new(t.name.clone(), part));
        let text = |c: &Constraint| parts(&Sqlite, to, &Domains::new(), &Table { constraints: vec![c.clone()], ..Table::new(t.name.clone()) }, false).into_values().map(|t| t.norm).collect::<String>();
        let has = |t: &Table, c: &Constraint| t.constraints.iter().any(|x| x.name == c.name && text(x) == text(c));
        for c in was.constraints.iter().filter(|c| !has(t, c)) {
            steps.push(alter(format!("DROP CONSTRAINT {}", quote(&c.name)), Part::Constraint { name: c.name.clone() }));
        }
        for f in was.foreign_keys.iter().filter(|f| !t.foreign_keys.iter().any(|x| x.name == f.name)) {
            steps.push(alter(format!("DROP CONSTRAINT {}", quote(&f.name)), Part::ForeignKey { name: f.name.clone() }));
        }
        for c in &t.columns {
            let part = Part::Column { name: c.name.clone() };
            let Some(old) = was.columns.iter().find(|x| x.name == c.name) else {
                let key = own_key(t, &c.name).map(|f| {
                    let line = foreign_key_line(f);
                    format!(" {}", line.replacen(&format!("FOREIGN KEY ({}) ", quote(&c.name)), "", 1))
                });
                let mut s = alter(format!("ADD COLUMN {}{}", column_line(c), key.unwrap_or_default()), part);
                if c.not_null && c.generated.is_none() && no_default(c) {
                    let message = pick("Colonna NOT NULL senza default: fallirà se la tabella ha righe ({n})", "NOT NULL column without a default: it fails if the table has rows ({n})");
                    s.impact = Some(Impact { sql: format!("SELECT count(*) FROM {}", old_table(&t.name)), message: message.into() });
                }
                steps.push(s);
                continue;
            };
            if old.not_null && !c.not_null {
                steps.push(alter(format!("ALTER COLUMN {} DROP NOT NULL", quote(&c.name)), part));
            } else if c.not_null && !old.not_null {
                let options = crate::sql::write::native_options(&c.native_options);
                let mut s = alter(format!("ALTER COLUMN {} SET NOT NULL{options}", quote(&c.name)), part);
                let count = format!("SELECT count(*) FROM {} WHERE {} IS NULL", old_table(&t.name), old_column(&t.name, &c.name));
                s.impact = Some(Impact { sql: count, message: pick("{n} righe con NULL: il comando fallirà", "{n} rows with NULL: the statement will fail").into() });
                steps.push(s);
            }
        }
        for c in was.columns.iter().filter(|c| !t.columns.iter().any(|x| x.name == c.name)) {
            let s = alter(format!("DROP COLUMN {}", quote(&c.name)), Part::Column { name: c.name.clone() });
            let count = format!("SELECT count(*) FROM {} WHERE {} IS NOT NULL", old_table(&t.name), quote(&c.name));
            steps.push(destructive(s, pick("Elimina la colonna e i suoi dati", "Drops the column and its data"), count, pick("Elimina i dati di {n} righe", "Deletes the data of {n} rows")));
        }
        for c in t.constraints.iter().filter(|c| !has(was, c)) {
            steps.push(alter(format!("ADD {}", constraint_line(c)), Part::Constraint { name: c.name.clone() }));
        }
    }

    for t in to.tables.values().filter(|t| !now.tables.contains_key(&t.name)) {
        let mut alone = t.clone();
        alone.indexes.clear();
        steps.push(step(write_table(&alone).trim_end().into(), &ItemKey::new(t.name.clone(), Part::Table)));
        steps.extend(t.indexes.iter().map(|i| step(format!("{};", i.definition), &ItemKey::new(t.name.clone(), Part::Table))));
    }
    for (was, t) in now.tables.values().filter_map(|t| Some((t, to.tables.get(&t.name)?))) {
        steps.extend(t.indexes.iter().filter(|i| !same_index(was, i)).map(|i| step(format!("{};", i.definition), &index_key(t, i))));
    }
    for ((kind, q), v) in wanted.iter().filter(|(k, _)| k.0 == "table" && !had.contains_key(k)) {
        steps.extend(v.iter().filter(|o| o.kind == "table").chain(v.iter().filter(|o| o.kind != "table")).map(|o| text_step(o, &object_key(kind, q))));
    }
    for kind in ["view", "trigger"] {
        steps.extend(changes(&wanted, &had, kind).iter().map(|(o, key)| text_step(o, key)));
    }
    // Dropping a table deletes its rows first, and with them the ones that refer to it.
    if steps.iter().any(|s: &Step| s.sql.starts_with("DROP TABLE ")) {
        let set = |on: &str, phase, restores| Step { sql: format!("PRAGMA foreign_keys = {on};"), item: None, destructive: false, note: None, phase, restores, impact: None };
        steps.insert(0, set("OFF", Phase::Before, false));
        steps.push(set("ON", Phase::After, true));
    }
    Plan { steps, ..Plan::default() }
}
