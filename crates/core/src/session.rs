//! An open Project with undo/redo and save state (SPEC §3.1). The Tauri app and the MCP server
//! both drive a `Session`; autosave and the file watcher only call [`Session::save`] and
//! [`Session::reload_from_disk`].

use crate::dialect::Dialect;
use crate::model::*;
use crate::ops::{apply_diagram_op, apply_model_op, DiagramOp, ModelOp, State};
use crate::project::moves::{Moves, StepIds, Track};
use crate::project::{Diagram, Project};
use crate::review::{self, AiMark, ReviewItem, ReviewOp, Scope};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

const COALESCE: Duration = Duration::from_millis(1200);

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Op {
    Model(ModelOp),
    Diagram(DiagramOp),
    /// Accept / Reject of Changes to review (UI only, never via MCP).
    Review(ReviewOp),
}

/// What changed, for the UI: full new versions of changed objects and the keys that disappeared.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub tables: Vec<Table>,
    pub removed_tables: Vec<QName>,
    /// The whole object list, when it changed.
    pub objects: Option<Vec<ObjectSummary>>,
    /// All issues after the change (file issues and lint), when anything changed.
    pub issues: Option<Vec<Issue>>,
    pub diagrams: BTreeMap<String, Diagram>,
    pub removed_diagrams: Vec<String>,
    /// All Changes to review, when anything changed.
    pub review: Option<Vec<ReviewItem>>,
}

/// An opaque object as listed in the UI tree.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectSummary {
    pub kind: String,
    pub name: Option<QName>,
    pub file: Option<String>,
}

/// The whole open Project as the UI first sees it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectView {
    pub root: String,
    pub name: String,
    pub dialect: Dialect,
    pub tables: Vec<Table>,
    pub objects: Vec<ObjectSummary>,
    pub diagrams: BTreeMap<String, Diagram>,
    pub issues: Vec<Issue>,
    pub review: Vec<ReviewItem>,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// Result of an edit, undo or redo.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApplyResult {
    pub patch: Patch,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// Before/after of the objects one step changed (`None` = absent).
#[derive(Clone, Debug, Default)]
struct Delta {
    tables: BTreeMap<QName, (Option<Table>, Option<Table>)>,
    diagrams: BTreeMap<String, (Option<Diagram>, Option<Diagram>)>,
    /// Objects kept as text: the whole list before and after, when it changed.
    opaque: Option<(Vec<Opaque>, Vec<Opaque>)>,
}

impl Delta {
    fn between(before: &State, after: &State) -> Self {
        Delta {
            tables: diff(&before.tables, &after.tables),
            diagrams: diff(&before.diagrams, &after.diagrams),
            opaque: (before.opaque != after.opaque).then(|| (before.opaque.clone(), after.opaque.clone())),
        }
    }

    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.diagrams.is_empty() && self.opaque.is_none()
    }

    fn scope(&self) -> Scope {
        Scope { tables: Some(self.tables.keys().cloned().collect()), diagrams: Some(self.diagrams.keys().cloned().collect()), objects: self.opaque.is_some() }
    }

    /// Applies the delta to a state (forwards or backwards), without checks.
    fn apply_to(&self, s: &mut State, backwards: bool) {
        for (k, (a, b)) in &self.tables {
            match if backwards { a } else { b } {
                Some(t) => s.tables.insert(k.clone(), t.clone()),
                None => s.tables.remove(k),
            };
        }
        for (k, (a, b)) in &self.diagrams {
            match if backwards { a } else { b } {
                Some(d) => s.diagrams.insert(k.clone(), d.clone()),
                None => s.diagrams.remove(k),
            };
        }
        if let Some((a, b)) = &self.opaque {
            s.opaque = if backwards { a.clone() } else { b.clone() };
        }
    }
}

struct Step {
    key: Option<String>,
    at: Instant,
    delta: Delta,
    /// What the step changed in the Accepted state.
    accepted: Delta,
    tables: StepIds<QName>,
    diagrams: StepIds<String>,
}

/// The identities before and after of what a step changed.
fn step_ids<K: Ord + Clone, V>(changed: &BTreeMap<K, (Option<V>, Option<V>)>, before: &Track<K>, after: &Track<K>) -> StepIds<K> {
    changed.iter().map(|(k, (a, b))| (k.clone(), (a.as_ref().map(|_| before.id(k)), b.as_ref().map(|_| after.id(k))))).collect()
}

/// The names one operation took away and the ones it added.
fn removed_added<K: Ord + Clone, V>(before: &BTreeMap<K, V>, after: &BTreeMap<K, V>) -> (Vec<K>, Vec<K>) {
    let only = |a: &BTreeMap<K, V>, b: &BTreeMap<K, V>| a.keys().filter(|k| !b.contains_key(k)).cloned().collect();
    (only(before, after), only(after, before))
}

pub struct Session {
    pub project: Project,
    undo: Vec<Step>,
    redo: Vec<Step>,
    dirty: bool,
    /// The Accepted state (SPEC §7.4); `None` when review is off (tests, read-only use).
    accepted: Option<State>,
    accepted_dirty: bool,
}

fn diff<K: Ord + Clone, V: PartialEq + Clone>(a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> BTreeMap<K, (Option<V>, Option<V>)> {
    let keys: BTreeSet<&K> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .map(|k| ((*k).clone(), (a.get(k).cloned(), b.get(k).cloned())))
        .collect()
}

impl Session {
    pub fn new(project: Project) -> Self {
        Self { project, undo: vec![], redo: vec![], dirty: false, accepted: None, accepted_dirty: false }
    }

    /// A session that tracks Changes to review, with the Accepted state stored in the Project
    /// (created from the current files the first time, everything unmarked accepted).
    pub fn with_review(project: Project) -> Result<Self, String> {
        let mut s = Self::new(project);
        let stored = review::store::load(&s.project.root)?;
        s.accepted_dirty = stored.is_none();
        s.accepted = Some(stored.unwrap_or_else(|| review::initial(&s.state())));
        s.save_accepted()?;
        Ok(s)
    }

    fn save_accepted(&mut self) -> Result<(), String> {
        if let (true, Some(acc)) = (self.accepted_dirty, &self.accepted) {
            review::store::save(&self.project.root, acc)?;
            self.accepted_dirty = false;
        }
        Ok(())
    }

    /// Takes the Accepted state another window on this Project may have saved: with an old one, this
    /// session would mark again what was accepted there, and the two would undo each other forever.
    /// Ours wins while it waits to be saved; an unreadable one is ignored. Returns whether it changed.
    fn refresh_accepted(&mut self) -> Result<bool, String> {
        let Some(acc) = self.accepted.as_ref().filter(|_| !self.accepted_dirty) else { return Ok(false) };
        let Some(stored) = review::store::load(&self.project.root)? else { return Ok(false) };
        let changed = !Delta::between(acc, &stored).is_empty();
        if changed {
            self.accepted = Some(stored);
        }
        Ok(changed)
    }

    /// The Changes to review.
    pub fn review(&self) -> Vec<ReviewItem> {
        self.accepted.as_ref().map(|a| review::items(&self.state(), a)).unwrap_or_default()
    }

    pub fn accepted(&self) -> Option<&State> {
        self.accepted.as_ref()
    }

    pub fn state(&self) -> State {
        State { dialect: self.project.schema.dialect, tables: self.project.schema.tables.clone(), opaque: self.project.schema.opaque.clone(), diagrams: self.project.diagrams.clone() }
    }

    fn set_state(&mut self, s: State) {
        self.project.schema.tables = s.tables;
        self.project.schema.opaque = s.opaque;
        self.project.diagrams = s.diagrams;
    }

    fn patch_of(&self, delta: &Delta) -> Patch {
        let mut p = Patch { objects: delta.opaque.as_ref().map(|_| self.objects()), issues: Some(self.issues()), review: Some(self.review()), ..Patch::default() };
        for k in delta.tables.keys() {
            match self.project.schema.tables.get(k) {
                Some(t) => p.tables.push(t.clone()),
                None => p.removed_tables.push(k.clone()),
            }
        }
        for k in delta.diagrams.keys() {
            match self.project.diagrams.get(k) {
                Some(d) => {
                    p.diagrams.insert(k.clone(), d.clone());
                }
                None => p.removed_diagrams.push(k.clone()),
            }
        }
        p
    }

    /// Applies a batch from the UI atomically. Edits with the same `key` within 1.2 s merge into one
    /// undo step (typing, dragging). The Accepted state follows UI edits of unmarked objects.
    pub fn apply(&mut self, ops: Vec<Op>, key: Option<String>) -> Result<Patch, String> {
        self.apply_inner(ops, key, None)
    }

    /// Applies a batch from an agent: changed objects get the mark `m` (SPEC §7.4). Review
    /// operations are refused.
    pub fn apply_marked(&mut self, ops: Vec<Op>, m: &AiMark) -> Result<Patch, String> {
        if ops.iter().any(|o| matches!(o, Op::Review(_))) {
            return Err(crate::lang::pick("Accetta e Rifiuta si fanno solo dall'app", "Accept and Reject are only done from the app").into());
        }
        self.apply_inner(ops, None, Some(m))
    }

    fn apply_inner(&mut self, ops: Vec<Op>, key: Option<String>, mark: Option<&AiMark>) -> Result<Patch, String> {
        let before = self.state();
        let mut next = before.clone();
        let acc_before = self.accepted.clone().unwrap_or_default();
        let mut acc = acc_before.clone();
        let mut reviewed = false;
        let mut moves = self.project.moves.clone();
        for op in ops {
            record(&mut moves, &op);
            match op {
                Op::Model(m) => apply_model_op(&mut next, m)?,
                Op::Diagram(d) => apply_diagram_op(&mut next, d)?,
                Op::Review(r) => {
                    if self.accepted.is_none() {
                        return Err(crate::lang::pick("Revisione non attiva per questo Progetto", "Review is not active for this Project").into());
                    }
                    reviewed = true;
                    let before = next.clone();
                    review::apply(&mut next, &mut acc, r)?;
                    let (removed, added) = removed_added(&before.tables, &next.tables);
                    moves.tables.rejected(&removed, &added);
                    let (removed, added) = removed_added(&before.diagrams, &next.diagrams);
                    moves.diagrams.rejected(&removed, &added);
                }
            }
        }
        let delta = Delta::between(&before, &next);
        if let Some(m) = mark.filter(|_| self.accepted.is_some() && !delta.is_empty()) {
            review::mark(&mut next, &before, &acc, m, &delta.scope(), true)?;
        } else if reviewed {
            // Objects back to their accepted value (e.g. an index after its table's rename was
            // rejected) lose their mark.
            let same = next.clone();
            review::mark(&mut next, &same, &acc, &AiMark::now(review::EXTERNAL), &Scope::all(), false)?;
        } else if self.accepted.is_some() && !delta.is_empty() {
            review::sync(&mut acc, &before, &next, &delta.scope(), false)?;
        }
        let delta = Delta::between(&before, &next);
        let acc_delta = Delta::between(&acc_before, &acc);
        if delta.is_empty() && acc_delta.is_empty() {
            return Ok(Patch::default());
        }
        if !delta.tables.is_empty() || delta.opaque.is_some() {
            // What the files already had wrong does not stop the edits of the rest.
            let lang = next.dialect.language()?;
            let now = lang.refused(&next.tables, &next.opaque);
            if !now.is_empty() {
                let was = lang.refused(&before.tables, &before.opaque);
                if let Some(message) = now.difference(&was).next() {
                    return Err(message.clone());
                }
            }
        }
        // Every changed table must read back as itself: catches unvalidated fields (index
        // definitions, collations, names, NUL, malformed annotations) before they reach a file.
        for t in delta.tables.values().filter_map(|(_, after)| after.as_ref()) {
            let lang = next.dialect.language()?;
            match lang.read("check.sql", &lang.write_table(t)) {
                Ok((schema, _)) if schema.opaque.is_empty() && schema.tables.get(&t.name) == Some(t) && schema.tables.len() == 1 => {}
                _ => return Err(crate::tr!("{}: la modifica produrrebbe SQL che non si rilegge uguale; rifiutata", "{}: the change would produce SQL that does not read back the same; rejected", t.name)),
            }
        }
        if let Some(p) = delta.diagrams.keys().find(|p| self.project.invalid_files.contains(*p)) {
            return Err(crate::tr!("{p} non è valido: correggi il file prima di modificare il diagramma", "{p} is not valid: fix the file before changing the diagram"));
        }
        self.set_state(next);
        let tables = step_ids(&delta.tables, &self.project.moves.tables, &moves.tables);
        let diagrams = step_ids(&delta.diagrams, &self.project.moves.diagrams, &moves.diagrams);
        self.project.moves = moves;
        if self.accepted.is_some() && !acc_delta.is_empty() {
            self.accepted = Some(acc);
            self.accepted_dirty = true;
        }
        self.dirty = true;
        if mark.is_some() {
            // Agent edits are not undone from the app: they are rejected.
            return Ok(self.patch_of(&delta));
        }
        self.redo.clear();
        let now = Instant::now();
        match self.undo.last_mut() {
            Some(last) if key.is_some() && last.key == key && now.duration_since(last.at) < COALESCE => {
                merge(&mut last.delta, delta.clone());
                merge(&mut last.accepted, acc_delta);
                merge_pairs(&mut last.tables, tables);
                merge_pairs(&mut last.diagrams, diagrams);
                last.at = now;
            }
            _ => self.undo.push(Step { key, at: now, delta: delta.clone(), accepted: acc_delta, tables, diagrams }),
        }
        Ok(self.patch_of(&delta))
    }

    /// Marks `esterna` the changes found in the files that nobody marked (SPEC §7.4: the app does
    /// it after 2 s of quiet). Not an undo step. `None` when nothing needed a mark.
    pub fn mark_external(&mut self) -> Result<Option<Patch>, String> {
        self.refresh_accepted()?;
        let Some(acc) = &self.accepted else { return Ok(None) };
        let before = self.state();
        let mut next = before.clone();
        review::mark(&mut next, acc, acc, &AiMark::now(review::EXTERNAL), &Scope::all(), false)?;
        let delta = Delta::between(&before, &next);
        if delta.is_empty() {
            return Ok(None);
        }
        self.set_state(next);
        self.dirty = true;
        self.forget_keys();
        Ok(Some(self.patch_of(&delta)))
    }

    /// After a Git checkout or pull: what is in the files now is accepted, except what carries a
    /// mark (marks committed by others stay to review) and deletions: a commit of an agent's own
    /// work also moves HEAD, and deletions carry no mark, so they stay to review.
    pub fn realign_accepted(&mut self) -> Result<Option<Patch>, String> {
        let current = self.state();
        let Some(acc) = self.accepted.as_mut() else { return Ok(None) };
        let snapshot = acc.clone();
        review::sync(acc, &snapshot, &current, &Scope::all(), true)?;
        if Delta::between(&snapshot, acc).is_empty() {
            return Ok(None);
        }
        self.accepted_dirty = true;
        Ok(Some(Patch { review: Some(self.review()), ..Patch::default() }))
    }

    /// A pull or merge moved HEAD from `old` to `new`: what those commits changed is accepted, even
    /// while uncommitted local edits wait (they stay to review as `esterna`). Marks committed by
    /// others and deletions stay to review, as in `realign_accepted`.
    pub fn accept_range(&mut self, old: &State, new: &State) -> Result<(), String> {
        let Some(acc) = self.accepted.as_mut() else { return Ok(()) };
        let snapshot = acc.clone();
        review::sync(acc, old, new, &Scope::all(), true)?;
        if Delta::between(&snapshot, acc).is_empty() {
            return Ok(());
        }
        self.accepted_dirty = true;
        self.save_accepted()
    }

    fn forget_keys(&mut self) {
        // A later edit must not merge into a step from before.
        self.undo.iter_mut().for_each(|s| s.key = None);
    }

    pub fn view(&self) -> ProjectView {
        let p = &self.project;
        ProjectView {
            root: p.root.to_string_lossy().into_owned(),
            name: p.config.name.clone(),
            dialect: p.config.dialect,
            tables: p.schema.tables.values().cloned().collect(),
            objects: self.objects(),
            diagrams: p.diagrams.clone(),
            issues: self.issues(),
            review: self.review(),
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
        }
    }

    /// Issues of the files as read, plus the lint of the current model.
    pub fn issues(&self) -> Vec<Issue> {
        // Entities of missing tables are checked on the current diagrams, not as they were read.
        let mut v: Vec<Issue> = self.project.issues.iter().filter(|i| i.code != "orphan-entity").cloned().collect();
        v.extend(self.project.orphan_entities());
        v.extend(crate::lint::lint(&self.project.schema, &self.project.config));
        v
    }

    /// Objects kept as text, one line per object (not per OWNER/COMMENT statement).
    fn objects(&self) -> Vec<ObjectSummary> {
        let p = &self.project;
        p.schema
            .opaque
            .iter()
            .filter(|o| crate::project::layout::stmt_rank(&o.sql) == 0)
            .map(|o| ObjectSummary { kind: o.kind.clone(), name: o.name.clone(), file: o.source.clone() })
            .collect()
    }

    pub fn result(&self, patch: Patch) -> ApplyResult {
        ApplyResult { patch, can_undo: self.can_undo(), can_redo: self.can_redo() }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Reverts the last step. Refused when one of its objects changed since (by an agent, an editor
    /// or a reload), so undo never overwrites someone else's work.
    pub fn undo(&mut self) -> Result<Patch, String> {
        let step = self.undo.pop().ok_or(crate::lang::pick("Niente da annullare", "Nothing to undo"))?;
        match self.swap(&step, true) {
            Ok(p) => {
                self.redo.push(step);
                Ok(p)
            }
            Err(e) => {
                self.undo.push(step);
                Err(e)
            }
        }
    }

    pub fn redo(&mut self) -> Result<Patch, String> {
        let step = self.redo.pop().ok_or(crate::lang::pick("Niente da ripetere", "Nothing to redo"))?;
        match self.swap(&step, false) {
            Ok(p) => {
                self.undo.push(Step { at: Instant::now() - COALESCE, ..step });
                Ok(p)
            }
            Err(e) => {
                self.redo.push(step);
                Err(e)
            }
        }
    }

    fn swap(&mut self, step: &Step, backwards: bool) -> Result<Patch, String> {
        let Step { delta, accepted, .. } = step;
        let pick = |pair: &(Option<Table>, Option<Table>)| if backwards { (pair.1.clone(), pair.0.clone()) } else { (pair.0.clone(), pair.1.clone()) };
        for (k, pair) in &delta.tables {
            if self.project.schema.tables.get(k).cloned() != pick(pair).0 {
                return Err(crate::tr!("{k} è stata modificata da fuori: annullamento rifiutato", "{k} was changed from outside: undo rejected"));
            }
        }
        for (k, (a, b)) in &delta.diagrams {
            let expect = if backwards { b } else { a };
            if self.project.diagrams.get(k) != expect.as_ref() {
                return Err(crate::tr!("{k} è stato modificato da fuori: annullamento rifiutato", "{k} was changed from outside: undo rejected"));
            }
        }
        if let Some((a, b)) = &delta.opaque
            && !same_objects(&self.project.schema.opaque, if backwards { b } else { a })
        {
            return Err(crate::lang::pick("Viste e altri oggetti sono stati modificati da fuori: annullamento rifiutato", "Views and other objects were changed from outside: undo rejected").into());
        }
        if let Some(acc) = self.accepted.as_mut()
            && !accepted.is_empty()
        {
            accepted.apply_to(acc, backwards);
            self.accepted_dirty = true;
        }
        for (k, pair) in &delta.tables {
            match pick(pair).1 {
                Some(t) => self.project.schema.tables.insert(k.clone(), t),
                None => self.project.schema.tables.remove(k),
            };
        }
        for (k, (a, b)) in &delta.diagrams {
            match if backwards { a } else { b } {
                Some(d) => self.project.diagrams.insert(k.clone(), d.clone()),
                None => self.project.diagrams.remove(k),
            };
        }
        if let Some((a, b)) = &delta.opaque {
            self.project.schema.opaque = if backwards { a.clone() } else { b.clone() };
        }
        self.project.moves.tables.swap(&step.tables, backwards);
        self.project.moves.diagrams.swap(&step.diagrams, backwards);
        self.dirty = true;
        Ok(self.patch_of(delta))
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn save(&mut self) -> Result<crate::project::SaveReport, String> {
        let r = self.project.save()?;
        self.save_accepted()?;
        // Conflicting files keep their edits in memory only; the next reload resolves them.
        self.dirty = !r.conflicts.is_empty();
        Ok(r)
    }

    /// Changes the environments in `open-schema.yaml` and saves; the same ones leave the file alone.
    /// When the file was also changed outside, nothing of it changes. Returns the other conflicts.
    pub fn set_environments(&mut self, environments: Vec<crate::project::Environment>) -> Result<Vec<String>, String> {
        if environments == self.project.config.environments() {
            return Ok(vec![]);
        }
        let old = self.project.set_environments(environments);
        let file = crate::project::CONFIG_FILE;
        match self.save() {
            Ok(r) if !r.conflicts.iter().any(|c| c == file) => Ok(r.conflicts),
            saved => {
                self.project.restore_config(old);
                saved.and(Err(crate::tr!("Modificati anche fuori dall'app, non sovrascritti: {}", "Also changed outside the app, not overwritten: {}", file)))
            }
        }
    }

    /// Re-reads the folder after an external change. Pending edits are saved first; files changed
    /// outside are never overwritten, so for those the disk version wins and they are returned as
    /// conflicts. Returns `None` as patch when the disk only holds what this session wrote.
    pub fn reload_from_disk(&mut self) -> Result<(Option<Patch>, Vec<String>), String> {
        let conflicts = if self.dirty { self.save()?.conflicts } else { vec![] };
        let fresh = self.project.reopen()?;
        let delta = Delta {
            tables: diff(&self.project.schema.tables, &fresh.schema.tables),
            diagrams: diff(&self.project.diagrams, &fresh.diagrams),
            opaque: (!same_objects(&fresh.schema.opaque, &self.project.schema.opaque)).then(|| (self.project.schema.opaque.clone(), fresh.schema.opaque.clone())),
        };
        let accepted = self.refresh_accepted()?;
        let changed = !delta.is_empty() || accepted || fresh.issues != self.project.issues;
        self.project = fresh;
        self.dirty = false;
        if changed {
            self.forget_keys();
        }
        Ok((changed.then(|| self.patch_of(&delta)), conflicts))
    }
}

/// Notes what a save cannot tell from names: which content was dropped and which was renamed.
fn record(moves: &mut Moves, op: &Op) {
    match op {
        Op::Model(ModelOp::CreateTable { table }) => moves.tables.create(&table.name),
        Op::Model(ModelOp::DropTable { table }) => moves.tables.drop_it(table),
        Op::Model(ModelOp::RenameTable { table, new_name }) => moves.tables.rename(table, new_name),
        Op::Diagram(DiagramOp::CreateDiagram { path, .. }) => moves.diagrams.create(path),
        Op::Diagram(DiagramOp::DeleteDiagram { path }) => moves.diagrams.drop_it(path),
        Op::Diagram(DiagramOp::RenameDiagram { path, new_path: Some(to), .. }) => moves.diagrams.rename(path, to),
        _ => {}
    }
}

/// Same objects, whatever file they were read from and in whatever order (both change when a
/// save moves objects to their canonical files and the folder is read again).
fn same_objects(a: &[Opaque], b: &[Opaque]) -> bool {
    let key = |v: &[Opaque]| {
        let mut k: Vec<_> = v.iter().map(|o| (o.kind.clone(), o.name.clone(), o.sql.clone(), o.annotations.iter().map(|a| a.raw.clone()).collect::<Vec<_>>())).collect();
        k.sort();
        k
    };
    key(a) == key(b)
}

/// Coalesces a later step into an earlier one: each object keeps the oldest "before".
fn merge(into: &mut Delta, later: Delta) {
    merge_pairs(&mut into.tables, later.tables);
    merge_pairs(&mut into.diagrams, later.diagrams);
    if let Some((before, after)) = later.opaque {
        let before = into.opaque.take().map_or(before, |(b, _)| b);
        into.opaque = Some((before, after));
    }
}

fn merge_pairs<K: Ord, V>(into: &mut BTreeMap<K, (V, V)>, later: BTreeMap<K, (V, V)>) {
    for (k, (before, after)) in later {
        let before = into.remove(&k).map_or(before, |(b, _)| b);
        into.insert(k, (before, after));
    }
}
