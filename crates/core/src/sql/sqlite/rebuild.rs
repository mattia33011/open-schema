//! A table made again, for what SQLite cannot change in place: the old one is put aside, the new one takes its
//! name and its rows, the old one goes. Everything is verified before the commit.
//!
//! The old table is the one that is renamed, with `legacy_alter_table` on: so nothing that names the table is
//! rewritten, and the new text is stored as it was written. Foreign keys are off, or dropping the old table would
//! delete the rows that refer to it.

use super::compare::facts;
use super::names::{quote, quote_list, unquote};
use super::read::{made_name, AUTOINCREMENT};
use super::tokens::statements;
use super::write::write_table;
use super::Sqlite;
use crate::lang::pick;
use crate::model::*;
use crate::plan::{Phase, Step, Verification};
use crate::sql::Language;
use std::collections::BTreeSet;

/// What the tables were before: `what`, `name`, `n`.
const BEFORE: &str = "temp.open_schema_before";
/// The rows that already refer to nothing.
const VIOLATIONS: &str = "temp.open_schema_violations";

fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn has_rowid(t: &Table) -> bool {
    !t.native_options.iter().any(|o| o.eq_ignore_ascii_case("WITHOUT ROWID"))
}

fn is_stored(c: &&Column) -> bool {
    c.generated.is_none()
}

/// The column that is the `rowid` itself.
pub fn rowid_column(t: &Table) -> Option<&str> {
    let key = t.constraints.iter().find_map(|c| match &c.kind {
        ConstraintKind::PrimaryKey { columns } => Some(columns),
        _ => None,
    })?;
    let [name] = key.as_slice() else { return None };
    t.columns.iter().find(|c| &c.name == name && c.data_type.eq_ignore_ascii_case("INTEGER")).map(|c| c.name.as_str())
}

/// How to write the `rowid` of both tables, when it can stay the same and is not a column already.
fn kept_rowid(was: &Table, t: &Table) -> Option<&'static str> {
    if !has_rowid(was) || !has_rowid(t) || rowid_column(t).is_some() {
        return None;
    }
    let free = |name: &&str| [was, t].iter().all(|t| !t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(name)));
    ["rowid", "_rowid_", "oid"].into_iter().find(free)
}

fn counts_up(t: &Table) -> bool {
    t.constraints.iter().any(|c| c.native_options.iter().any(|o| o == AUTOINCREMENT))
}

/// A name nothing has.
fn aside(name: &str, schemas: [&Schema; 2]) -> String {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for s in schemas {
        taken.extend(s.tables.values().flat_map(|t| t.indexes.iter().map(|i| &i.name).chain([&t.name.name])).map(|n| n.to_ascii_lowercase()));
        taken.extend(s.opaque.iter().filter_map(|o| made_name(&o.sql)).map(|n| n.to_ascii_lowercase()));
    }
    let numbered = (2..).map(|n| format!("{name}_old{n}"));
    [format!("{name}_old")].into_iter().chain(numbered).find(|n| !taken.contains(&n.to_ascii_lowercase())).unwrap()
}

/// The columns whose values go: not the ones that were only calculated.
pub fn lost<'a>(was: &'a Table, t: &Table) -> Vec<&'a str> {
    was.columns.iter().filter(is_stored).filter(|c| !t.columns.iter().any(|x| x.name == c.name)).map(|c| c.name.as_str()).collect()
}

/// The statements that make `t` again from `was`, without its triggers. The copy is the one marked destructive
/// when values go.
pub fn statements_of(was: &Table, t: &Table, schemas: [&Schema; 2]) -> Vec<(String, bool)> {
    let (name, old) = (quote(&t.name.name), aside(&t.name.name, schemas));
    let (text, old_text, old) = (literal(&t.name.name), literal(&old), quote(&old));
    let mut alone = t.clone();
    alone.indexes.clear();
    let mut out = vec![
        "PRAGMA legacy_alter_table = ON;".to_string(),
        format!("ALTER TABLE {name} RENAME TO {old};"),
        "PRAGMA legacy_alter_table = OFF;".to_string(),
        write_table(&alone).trim_end().to_string(),
    ];
    let rowid = kept_rowid(was, t);
    let both = t.columns.iter().filter(is_stored).filter(|c| was.columns.iter().any(|x| x.name == c.name)).map(|c| quote(&c.name));
    let columns: Vec<String> = rowid.map(String::from).into_iter().chain(both).collect();
    let copy = out.len();
    if !columns.is_empty() {
        let columns = columns.join(", ");
        // `OR ABORT`: a constraint may say to skip a row that breaks it, or to replace another.
        out.push(format!("INSERT OR ABORT INTO {name} ({columns}) SELECT {columns} FROM {old};"));
    }
    if let Some(r) = rowid {
        out.push(format!("INSERT INTO {BEFORE} SELECT 'rowid', {text}, count(*) FROM {old} AS o WHERE NOT EXISTS (SELECT 1 FROM {name} AS n WHERE n.{r} = o.{r});"));
    }
    if counts_up(was) && counts_up(t) {
        out.push(format!("DELETE FROM sqlite_sequence WHERE name = {text};"));
        out.push(format!("INSERT INTO sqlite_sequence (name, seq) SELECT {text}, seq FROM sqlite_sequence WHERE name = {old_text};"));
    }
    out.push(format!("DROP TABLE {old};"));
    out.extend(t.indexes.iter().map(|i| format!("{};", i.definition)));
    let destructive = !lost(was, t).is_empty();
    out.into_iter().enumerate().map(|(i, sql)| (sql, destructive && i == copy)).collect()
}

/// Whether SQLite can check the foreign keys of a table: otherwise it gives an error, not the rows.
pub fn can_check(t: &Table, s: &Schema) -> bool {
    t.foreign_keys.iter().all(|f| {
        // Of a table kept as text nothing is known.
        let Some(parent) = s.tables.values().find(|p| Sqlite.same_name(&p.name, &f.ref_table)) else {
            return !s.opaque.iter().any(|o| o.name.as_ref().is_some_and(|q| Sqlite.same_name(q, &f.ref_table)));
        };
        let same = |columns: &[String]| {
            let sorted = |v: &[String]| v.iter().map(|c| c.to_ascii_lowercase()).collect::<BTreeSet<_>>();
            columns.len() == f.columns.len() && (sorted(columns) == sorted(&f.ref_columns))
        };
        let collated = |columns: &[String]| columns.iter().any(|c| parent.columns.iter().any(|x| x.name.eq_ignore_ascii_case(c) && x.collation.is_some()));
        parent.constraints.iter().any(|c| match &c.kind {
            ConstraintKind::PrimaryKey { columns } => (f.ref_columns.is_empty() && columns.len() == f.columns.len()) || same(columns),
            ConstraintKind::Unique { columns, .. } => same(columns) && !collated(columns),
            ConstraintKind::Check { .. } => false,
        })
    })
}

/// The tables whose foreign keys a rebuild may break: the ones rebuilt and the ones that refer to them.
fn concerned<'a>(s: &'a Schema, rebuilt: &BTreeSet<QName>) -> Vec<&'a Table> {
    let refers = |t: &Table| t.foreign_keys.iter().any(|f| rebuilt.iter().any(|q| Sqlite.same_name(q, &f.ref_table)));
    s.tables.values().filter(|t| !t.foreign_keys.is_empty() && (rebuilt.contains(&t.name) || refers(t)) && can_check(t, s)).collect()
}

/// The rows that refer to nothing, with how many times: a row may do it with more than one foreign key.
fn violations(tables: &[&Table]) -> String {
    let one = |t: &&Table| format!("SELECT \"table\" AS child, rowid AS id, parent FROM pragma_foreign_key_check({})", literal(&t.name.name));
    let all = tables.iter().map(one).collect::<Vec<_>>().join(" UNION ALL ");
    let all = if all.is_empty() { "SELECT NULL AS child, NULL AS id, NULL AS parent WHERE 0".into() } else { all };
    format!("SELECT child, id, parent, count(*) AS n FROM ({all}) GROUP BY child, id, parent")
}

/// A step of no change in particular.
fn service(sql: String, phase: Phase) -> Step {
    Step { sql, item: None, destructive: false, note: None, phase, restores: false, impact: None }
}

/// Keeps what the verifications compare with. After the renames, before the first rebuild.
pub fn remember(now: &Schema, to: &Schema, rebuilt: &BTreeSet<QName>) -> Vec<Step> {
    let rows = |q: &QName| format!("SELECT 'rows' AS what, {} AS name, count(*) AS n FROM {}", literal(&q.name), quote(&q.name));
    let sequence = |q: &&QName| counts_up(&now.tables[*q]) && counts_up(&to.tables[*q]);
    let sequences = rebuilt.iter().filter(sequence).map(|q| format!("SELECT 'sequence', name, seq FROM sqlite_sequence WHERE name = {}", literal(&q.name)));
    // The tables to drop are gone by now.
    let children: Vec<&Table> = concerned(now, rebuilt).into_iter().filter(|t| to.tables.contains_key(&t.name)).collect();
    let before = rebuilt.iter().map(rows).chain(sequences).collect::<Vec<_>>().join(" UNION ALL ");
    vec![
        service(format!("CREATE TEMP TABLE open_schema_before AS {before};"), Phase::Inside),
        service(format!("CREATE TEMP TABLE open_schema_violations AS {};", violations(&children)), Phase::Inside),
    ]
}

/// After the commit: with a rollback they are gone already.
pub fn forget() -> Vec<Step> {
    [BEFORE, VIOLATIONS].map(|t| service(format!("DROP TABLE {t};"), Phase::After)).into()
}

/// What a trigger waits for, and the columns after `UPDATE OF`.
fn event(sql: &str) -> Option<(String, Vec<String>)> {
    let all = statements(sql).ok()?;
    let tokens = all.first()?;
    let at = tokens.iter().position(|t| ["INSERT", "UPDATE", "DELETE"].iter().any(|w| t.is(w)))?;
    let on = at + tokens[at..].iter().position(|t| t.is("ON"))?;
    let columns = tokens[at + 1..on].iter().filter(|t| !t.is("OF") && t.text != ",").map(|t| unquote(t.text).to_string()).collect();
    Some((tokens[at].text.to_ascii_uppercase(), columns))
}

/// The statement that wakes a trigger, only prepared: SQLite refuses it when the trigger does not work.
fn wakes(s: &Schema, trigger: &Opaque) -> Option<String> {
    let on = trigger.name.as_ref()?;
    let name = quote(&on.name);
    let (what, columns) = event(&trigger.sql)?;
    let column = columns.into_iter().next().or_else(|| {
        let t = s.tables.values().find(|t| Sqlite.same_name(&t.name, on))?;
        t.columns.iter().find(is_stored).map(|c| c.name.clone())
    });
    // The first number of an `EXPLAIN` that works is always 0.
    match (what.as_str(), column) {
        ("INSERT", _) => Some(format!("EXPLAIN INSERT INTO {name} DEFAULT VALUES;")),
        ("DELETE", _) => Some(format!("EXPLAIN DELETE FROM {name};")),
        (_, Some(c)) => Some(format!("EXPLAIN UPDATE {name} SET {0} = {0};", quote(&c))),
        _ => None,
    }
}

/// What has to be true before the commit.
pub fn verifications(now: &Schema, to: &Schema, rebuilt: &BTreeSet<QName>) -> Vec<Verification> {
    let check = |sql: String, what: String, message: String| Verification { sql, what, message };
    let mut out = vec![];
    for q in rebuilt {
        let (was, t) = (&now.tables[q], &to.tables[q]);
        let (name, text) = (&q.name, literal(&q.name));
        let kept = |what: &str| format!("FROM {BEFORE} WHERE what = '{what}' AND name = {text}");
        out.push(check(
            format!("SELECT abs(n - (SELECT count(*) FROM {})) {};", quote(name), kept("rows")),
            crate::tr!("Stesso numero di righe in {name}", "Same number of rows in {name}"),
            crate::tr!("Righe di differenza in {name}: {n}", "Rows of difference in {name}: {n}", n = "{n}"),
        ));
        if kept_rowid(was, t).is_some() {
            out.push(check(
                format!("SELECT n {};", kept("rowid")),
                crate::tr!("Stesso rowid per le righe di {name}", "Same rowid for the rows of {name}"),
                crate::tr!("Righe di {name} con un altro rowid: {n}", "Rows of {name} with another rowid: {n}", n = "{n}"),
            ));
        }
        if counts_up(was) && counts_up(t) {
            out.push(check(
                format!("SELECT count(*) {} AND n IS NOT (SELECT seq FROM sqlite_sequence WHERE name = {text});", kept("sequence")),
                crate::tr!("Stesso contatore AUTOINCREMENT di {name}", "Same AUTOINCREMENT counter of {name}"),
                crate::tr!("Il contatore AUTOINCREMENT di {name} è cambiato", "The AUTOINCREMENT counter of {name} changed"),
            ));
        }
    }
    let tables = concerned(to, rebuilt);
    if !tables.is_empty() {
        let before = format!("SELECT b.n FROM {VIOLATIONS} AS b WHERE b.child = a.child AND b.id IS a.id AND b.parent = a.parent");
        out.push(check(
            format!("SELECT count(*) FROM ({}) AS a WHERE a.n > coalesce(({before}), 0);", violations(&tables)),
            pick("Nessuna nuova violazione delle chiavi esterne", "No new violation of the foreign keys").into(),
            pick("Righe che puntano a una riga che non esiste: {n}", "Rows that refer to a row that does not exist: {n}").into(),
        ));
    }

    // Everything that reads a rebuilt table, also through a view.
    let views: Vec<(&QName, BTreeSet<QName>)> = to.opaque.iter().filter(|o| o.kind == "view").filter_map(|o| Some((o.name.as_ref()?, facts(&o.sql).relations))).collect();
    let mut reached = rebuilt.clone();
    let reads = |relations: &BTreeSet<QName>, reached: &BTreeSet<QName>| relations.iter().any(|r| reached.iter().any(|q| Sqlite.same_name(q, r)));
    while let Some((q, _)) = views.iter().find(|(q, r)| !reached.contains(*q) && reads(r, &reached)) {
        reached.insert((*q).clone());
    }
    let views: Vec<&QName> = views.iter().map(|(q, _)| *q).filter(|q| reached.contains(*q)).collect();
    let triggers: Vec<&Opaque> = to.opaque.iter().filter(|o| o.kind == "trigger" && reads(&facts(&o.sql).relations, &reached)).collect();
    let indexes = rebuilt.iter().flat_map(|q| &to.tables[q].indexes).map(|i| i.name.clone());
    let names: Vec<String> = indexes.chain(views.iter().map(|q| q.name.clone())).chain(triggers.iter().filter_map(|o| made_name(&o.sql))).map(|n| literal(&n)).collect();
    if !names.is_empty() {
        out.push(check(
            format!("SELECT {} - count(*) FROM sqlite_schema WHERE name COLLATE NOCASE IN ({});", names.len(), names.join(", ")),
            pick("Indici, trigger e viste presenti", "Indexes, triggers and views are there").into(),
            pick("Ne mancano {n}", "{n} of them are missing").into(),
        ));
    }
    if !views.is_empty() {
        let read = |q: &&QName| format!("(SELECT count(*) FROM (SELECT * FROM {} LIMIT 0))", quote(&q.name));
        out.push(check(
            format!("SELECT {};", views.iter().map(read).collect::<Vec<_>>().join(" + ")),
            crate::tr!("Viste funzionanti: {}", "Views that work: {}", quote_list(&views.iter().map(|q| q.name.clone()).collect::<Vec<_>>())),
            String::new(),
        ));
    }
    for (sql, name) in triggers.iter().filter_map(|o| Some((wakes(to, o)?, made_name(&o.sql)?))) {
        out.push(check(sql, crate::tr!("Trigger funzionante: {name}", "Trigger that works: {name}"), String::new()));
    }
    out
}
