//! The plan of Applica (SPEC §5.2): which items go to the database, and the schema they lead to. The
//! statements that bring the database there are written by the language of the dialect.

use crate::compare::sync::{get_part, set_part, PartValue};
use crate::compare::{grants, prepare_db, prepare_project, rename_column_in, rename_table_in, Comparison, CompareOptions, Part, Side};
use crate::datasource::{role_from_db, role_to_db};
use crate::model::*;
use crate::sql::ScriptLanguage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanOptions {
    /// New indexes on existing tables with `CREATE INDEX CONCURRENTLY`, after the transaction.
    pub concurrently: bool,
    /// New checks and foreign keys on existing tables as `NOT VALID`, validated at the end.
    pub not_valid: bool,
    /// Everything in one transaction (the default).
    pub single_transaction: bool,
    /// A comment that changes makes its view or function again: a repeatable file has both.
    #[serde(skip)]
    pub whole_objects: bool,
    /// The copy of the database, for the plans that would make one.
    #[serde(default = "yes")]
    pub backup: bool,
}

fn yes() -> bool {
    true
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self { concurrently: false, not_valid: false, single_transaction: true, whole_objects: false, backup: true }
    }
}

/// A read-only check: `sql` returns one `bigint`; `message` has `{n}` for it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Impact {
    pub sql: String,
    pub message: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// One statement, ending with `;`.
    pub sql: String,
    /// Id of the compare item it belongs to.
    pub item: Option<String>,
    /// Loses data (or permissions): highlighted and confirmed.
    pub destructive: bool,
    pub note: Option<String>,
    pub phase: Phase,
    /// Of a step after the transaction: it puts back a state that a step before it changed, so it runs on
    /// failure too.
    pub restores: bool,
    pub impact: Option<Impact>,
}

/// When a step runs, with respect to the transaction of the plan.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// What has no effect inside a transaction, and the steps inside need (`PRAGMA foreign_keys = OFF`).
    Before,
    #[default]
    Inside,
    /// What the database refuses inside a transaction (`CONCURRENTLY`), or puts back a state.
    After,
}

/// A check between the last step of the transaction and the commit: if it fails, everything is rolled back.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    /// Returns one number: how many problems there are.
    pub sql: String,
    /// What is verified, for people to read.
    pub what: String,
    /// What is wrong when it fails: it has `{n}` for the number.
    pub message: String,
}

/// What the rows already there say about a step: how many cannot stay as they are.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The statement of the step.
    pub step: String,
    /// Id of the compare item the rows are about.
    pub item: String,
    /// Where the rows are, with the names of today.
    pub table: QName,
    pub filter: String,
    /// Returns their number.
    pub sql: String,
    /// It has `{n}` for the number, until they are counted.
    pub message: String,
    /// Nothing runs until these rows are corrected; otherwise their values change, and it is confirmed.
    pub blocks: bool,
    /// How many, once counted.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub rows: Option<i64>,
}

/// A table made again, with its rows copied: the database cannot change it in place.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rebuild {
    /// The item its steps have.
    pub item: String,
    /// Its name as people read it.
    pub table: String,
    /// The table of today.
    pub was: QName,
    /// Counts its rows.
    pub count: String,
    /// How many are copied, once counted.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub rows: Option<i64>,
    /// The `--` comments in its text, that go with it.
    pub comments: u32,
    /// The chosen items it carries out: they have no step of their own.
    pub items: Vec<String>,
    /// The ones that cannot be done in place: why it is made again.
    pub because: Vec<String>,
    /// The ones whose values go.
    pub loses: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Renames {
    pub tables: Vec<(QName, QName)>,
    /// Table (new name), old column, new column.
    pub columns: Vec<(QName, String, String)>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Chosen items left out, with the reason.
    pub excluded: Vec<(String, String)>,
    pub verifications: Vec<Verification>,
    pub rebuilds: Vec<Rebuild>,
    pub checks: Vec<Check>,
    /// The database is copied first: without the copy nothing runs.
    pub backup: bool,
}

impl Plan {
    /// What has to be corrected in the rows before anything runs.
    pub fn blocked(&self) -> Vec<&str> {
        self.checks.iter().filter(|c| c.blocks && c.rows.is_some_and(|n| n > 0)).map(|c| c.message.as_str()).collect()
    }
}

/// The privileges on the views of the database when the Project does not manage them.
fn unmanaged_view_grants(db: &Schema, prepared: &Schema, co: &CompareOptions, lang: &dyn ScriptLanguage) -> Vec<Opaque> {
    if co.grants() {
        return vec![];
    }
    let views: BTreeSet<&QName> = prepared.opaque.iter().filter(|o| o.kind == "view").filter_map(|o| o.name.as_ref()).collect();
    let on_views: Vec<&Opaque> = db.opaque.iter().filter(|o| o.kind == "grant" && o.name.as_ref().is_some_and(|q| views.contains(q))).collect();
    grants::normalize_all(lang, &on_views, &|r| role_from_db(co.ds, r))
}

/// The plan for the chosen compare items: target = database with the chosen Project items, renames
/// declared in the Project done in place. Database-side items, guessed renames and items with lint
/// errors are left out. `version`: the one the database gives; without it the statements are only the
/// ones that every supported version has.
pub fn plan(project: &Schema, db: &Schema, cmp: &Comparison, selected: &[String], o: &PlanOptions, co: &CompareOptions, version: Option<&str>) -> Result<Plan, String> {
    let lang = db.dialect.script_language()?;
    let (p, mut d) = (prepare_project(project, co), prepare_db(db, co));
    // Privileges the Project does not manage are the same before and after, so nothing changes them;
    // a view that has to be created again gets them back.
    d.opaque.extend(unmanaged_view_grants(db, &d, co, lang));
    let mut target = d.clone();
    let mut renames = Renames::default();
    let mut excluded = vec![];
    let chosen: Vec<_> = cmp.changes.iter().filter(|c| selected.contains(&c.id)).collect();
    let mut ok = vec![];
    for c in chosen {
        if let Some(why) = &c.blocked {
            excluded.push((c.id.clone(), why.clone()));
        } else if c.side == Side::Db || c.rename.as_ref().is_some_and(|r| r.proposed) {
            excluded.push((c.id.clone(), crate::lang::pick("Modifica del database: si importa con Sincronizza", "Change of the database: import it with Synchronize").into()));
        } else {
            ok.push(c);
        }
    }
    // Table renames first: a column rename is looked up under the table's new name.
    for c in ok.iter().filter(|c| c.key.part == Part::Table).chain(ok.iter().filter(|c| c.key.part != Part::Table)) {
        let Some(r) = &c.rename else { continue };
        match &c.key.part {
            Part::Table => {
                let old = r.old_table(&c.key.name);
                rename_table_in(&mut target, &old, &c.key.name);
                renames.tables.push((old, c.key.name.clone()));
            }
            Part::Column { name } => {
                rename_column_in(&mut target, &c.key.name, &r.from, name);
                renames.columns.push((c.key.name.clone(), r.from.clone(), name.clone()));
            }
            _ => {}
        }
    }
    for c in &ok {
        let mut v = get_part(&p, &c.key);
        match &mut v {
            // Owners the Project does not state, or the datasource ignores, stay as they are.
            Some(PartValue::Props { owner, .. }) if owner.is_none() || co.ds.ignore_owner => {
                *owner = target.tables.get(&c.key.name).and_then(|t| t.owner.clone());
            }
            Some(PartValue::Table(t)) if co.ds.ignore_owner => t.owner = None,
            Some(PartValue::Opaque(v)) if matches!(&c.key.part, Part::Object { object } if object == "view" || object == "sequence") => {
                if co.ds.ignore_owner {
                    v.retain(|o| lang.read_role(o).is_none());
                }
                if !v.is_empty() && v.iter().all(|o| lang.read_role(o).is_none())
                    && let Some(PartValue::Opaque(had)) = get_part(&d, &c.key)
                {
                    v.extend(had.into_iter().filter(|o| lang.read_role(o).is_some()));
                }
            }
            _ => {}
        }
        // A part renamed in the plan keeps its place: only its definition changes.
        if c.key.part == Part::Table && c.rename.is_some() && v.is_some() {
            continue;
        }
        // A part of a table the target does not have (its rename was not chosen) would create a
        // partial table.
        // A trigger is one too, when its table is modelled.
        let table_part = !matches!(c.key.part, Part::Table | Part::Grants | Part::Object { .. }) || matches!(&c.key.part, Part::Object { object } if object == "trigger" && p.tables.contains_key(&c.key.name));
        let as_text = matches!(c.key.part, Part::TablePart { .. }) && target.opaque.iter().any(|o| crate::compare::has_parts(&o.kind) && o.name.as_ref() == Some(&c.key.name));
        if table_part && !as_text && !target.tables.contains_key(&c.key.name) {
            excluded.push((c.id.clone(), crate::tr!("Scegli anche la creazione o il rename di {}", "Also choose the creation or the rename of {}", c.key.name)));
            continue;
        }
        set_part(&mut target, &c.key, v);
    }
    // What the Project says of a new table without a name of its own comes with it.
    let new: BTreeSet<&QName> = ok.iter().filter(|c| c.db.is_none() && matches!(&c.key.part, Part::Table | Part::Object { .. })).map(|c| &c.key.name).collect();
    if !new.is_empty() {
        target.opaque.extend(p.opaque.iter().filter(|o| o.name.is_none() && lang.about_tables(&o.sql).iter().any(|q| new.contains(q))).cloned());
        target.opaque.extend(p.opaque.iter().filter(|o| lang.table_part(o).is_some() && o.name.as_ref().is_some_and(|q| new.contains(q))).cloned());
    }
    // What stays as it is in the database, under the name the Project gives it.
    for (q, column, why) in lang.held_columns(&d, &target, &renames, version) {
        let table = renames.tables.iter().find(|(old, _)| *old == q).map_or(&q, |(_, new)| new);
        let name = renames.columns.iter().find(|(t, old, _)| t == table && *old == column).map_or(&column, |(_, _, new)| new);
        let columns = &d.tables[&q].columns;
        let Some((at, old)) = columns.iter().enumerate().find(|(_, c)| c.name == column) else { continue };
        let kept = Column { name: name.clone(), ..old.clone() };
        let Some(t) = target.tables.get_mut(table) else { continue };
        match t.columns.iter_mut().find(|c| c.name == *name) {
            Some(c) => *c = kept,
            None => t.columns.insert(at.min(t.columns.len()), kept),
        }
        let id = crate::compare::ItemKey::new(table.clone(), Part::Column { name: name.clone() }).id();
        if !excluded.iter().any(|(i, _)| *i == id) {
            excluded.push((id, why));
        }
    }
    let changed: BTreeSet<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    lang.follow_types(&d, &mut target, &p, &renames, &|k| !changed.contains(&k.id()));
    excluded.extend(lang.leave_out(&d, &mut target, &p, &renames, version));
    let made = lang.migrate(&d, &target, &renames, o, version, &|r| role_to_db(co.ds, r));
    excluded.extend(made.excluded);
    Ok(Plan { excluded, backup: made.backup && o.backup, ..made })
}

/// The plan as one SQL script for reading or export.
pub fn script(plan: &Plan, header: &str, o: &PlanOptions) -> String {
    let mut out = format!("-- {}\n", header.replace(['\n', '\r'], " "));
    let body = |out: &mut String, phase: Phase| {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for s in plan.steps.iter().filter(|s| s.phase == phase) {
            for r in plan.rebuilds.iter().filter(|r| s.item.as_ref() == Some(&r.item) && seen.insert(&r.item)) {
                out.push_str(&format!("\n-- {}", crate::tr!("RICOSTRUZIONE della tabella {}", "REBUILD of the table {}", r.table)));
                if let Some(n) = r.rows {
                    out.push_str(&crate::tr!(", righe da copiare: {n}", ", rows to copy: {n}"));
                }
                if r.comments > 0 {
                    out.push_str(&crate::tr!(", commenti -- che spariscono dal database: {}", ", -- comments that disappear from the database: {}", r.comments));
                }
            }
            if s.restores {
                out.push_str(&format!("\n-- {}", crate::lang::pick("Da eseguire anche se qualcosa prima non riesce", "To run also when something before it fails")));
            }
            if let Some(n) = &s.note {
                out.push_str(&format!("\n-- {}{}", if s.destructive { crate::lang::pick("DISTRUTTIVA: ", "DESTRUCTIVE: ") } else { "" }, n.replace(['\n', '\r'], " ")));
            }
            out.push_str(&format!("\n{}\n", s.sql));
        }
    };
    if plan.backup {
        out.push_str(&format!("-- {}\n", crate::lang::pick("Prima di tutto fai una copia del database", "First of all make a copy of the database")));
    }
    body(&mut out, Phase::Before);
    if o.single_transaction {
        out.push_str("BEGIN;\n");
    }
    body(&mut out, Phase::Inside);
    for v in &plan.verifications {
        let what = v.what.replace(['\n', '\r'], " ");
        let text = if o.single_transaction {
            crate::tr!("VERIFICA: {what}. Deve dare 0, altrimenti ROLLBACK al posto di COMMIT", "VERIFICATION: {what}. It must give 0, otherwise ROLLBACK in place of COMMIT")
        } else {
            crate::tr!("VERIFICA: {what}. Deve dare 0", "VERIFICATION: {what}. It must give 0")
        };
        out.push_str(&format!("\n-- {text}\n{}\n", v.sql));
    }
    if o.single_transaction {
        out.push_str("\nCOMMIT;\n");
    }
    body(&mut out, Phase::After);
    out
}
