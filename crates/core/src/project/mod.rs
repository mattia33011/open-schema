//! A Project folder: open, render, save (SPEC §2, §3.1).

pub mod config;
pub mod diagram;
pub mod layout;
pub(crate) mod moves;

use crate::dialect::Dialect;
use crate::model::*;
pub use config::{Config, Environment};
pub use diagram::Diagram;
use moves::{Leaving, Rendered};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "open-schema.yaml";

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub config: Config,
    pub schema: Schema,
    /// Project-relative path → diagram.
    pub diagrams: BTreeMap<String, Diagram>,
    pub issues: Vec<Issue>,
    /// Files that failed to parse: their objects are not in the model and they are never written.
    pub invalid_files: BTreeSet<String>,
    config_text: String,
    /// Content of every file this Project tracks, as last read or written. A save only touches a
    /// file whose disk content still equals this; anything else is a conflict.
    on_disk: BTreeMap<String, String>,
    /// Files that held statements or diagrams: only these may be deleted when their content moves.
    /// Empty and comment-only files are never deleted.
    owned: BTreeSet<String>,
    /// Which table or diagram each name and file holds, kept up to date by the [`crate::session::Session`].
    pub(crate) moves: moves::Moves,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveReport {
    pub written: Vec<String>,
    pub deleted: Vec<String>,
    /// Paths that would have overwritten a file that is currently invalid.
    pub skipped: Vec<String>,
    /// Paths changed outside since they were read: left untouched (their edits stay in memory).
    pub conflicts: Vec<String>,
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if e.file_type()?.is_dir() {
            walk(&p, ext, out)?;
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
    Ok(())
}

fn issue(severity: Severity, code: &str, message: String, file: &str) -> Issue {
    Issue { severity, code: code.into(), message, file: Some(file.into()), line: None, object: None, fix: None }
}

impl Project {
    /// Creates `open-schema.yaml`, `schema/` and `diagrams/` in an existing or new folder.
    pub fn create(root: impl Into<PathBuf>, name: &str) -> Result<Self, String> {
        Self::create_for(Dialect::default(), root, name)
    }

    /// [`Project::create`] for a database, which then never changes.
    pub fn create_for(dialect: Dialect, root: impl Into<PathBuf>, name: &str) -> Result<Self, String> {
        let root = root.into();
        if root.join(CONFIG_FILE).exists() {
            return Err(crate::tr!("{} contiene già un Progetto", "{} already contains a Project", root.display()));
        }
        fs::create_dir_all(root.join("schema")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("diagrams")).map_err(|e| e.to_string())?;
        fs::write(root.join(CONFIG_FILE), Config { dialect, ..Config::new(name) }.to_yaml()).map_err(|e| e.to_string())?;
        Self::open(root)
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self, String> {
        let root = root.into();
        let config_text = fs::read_to_string(root.join(CONFIG_FILE)).map_err(|e| format!("{CONFIG_FILE}: {e}"))?;
        let config = Config::parse(&config_text).map_err(|e| format!("{CONFIG_FILE}: {e}"))?;
        let mut issues = vec![];
        let mut invalid_files = BTreeSet::new();
        let mut on_disk = BTreeMap::from([(CONFIG_FILE.to_string(), config_text.clone())]);
        let mut owned = BTreeSet::new();

        let mut sql_files = vec![];
        walk(&root.join("schema"), "sql", &mut sql_files).map_err(|e| e.to_string())?;
        let mut parsed = vec![];
        // Files are never read in a dialect that is not the Project's.
        let lang = config.dialect.language();
        for p in sql_files {
            let path = rel(&root, &p);
            let Some(text) = read_text(&p, &path, &mut issues, &mut invalid_files) else { continue };
            match lang.clone().and_then(|l| l.parse(&unix_lines(&text))) {
                Ok((stmts, iss)) => {
                    if !stmts.is_empty() {
                        owned.insert(path.clone());
                    }
                    issues.extend(iss.into_iter().map(|mut i| {
                        i.file = Some(path.clone());
                        i
                    }));
                    parsed.push((path.clone(), stmts));
                }
                Err(e) => {
                    issues.push(issue(Severity::Error, "invalid-file", crate::tr!("File SQL non valido: {e}", "Invalid SQL file: {e}"), &path));
                    invalid_files.insert(path.clone());
                }
            }
            on_disk.insert(path, text);
        }
        let mut schema = Schema { dialect: config.dialect, ..Schema::default() };
        if let Ok(lang) = lang {
            let (read, iss) = lang.assemble(parsed);
            schema = read;
            issues.extend(iss);
        }

        let mut diagram_files = vec![];
        walk(&root.join("diagrams"), "yaml", &mut diagram_files).map_err(|e| e.to_string())?;
        let mut diagrams = BTreeMap::new();
        for p in diagram_files {
            let path = rel(&root, &p);
            let Some(text) = read_text(&p, &path, &mut issues, &mut invalid_files) else { continue };
            match Diagram::parse(&text) {
                Ok(d) => {
                    owned.insert(path.clone());
                    diagrams.insert(path.clone(), d);
                }
                Err(e) => {
                    issues.push(issue(Severity::Error, "invalid-file", crate::tr!("Diagramma non valido: {e}", "Invalid diagram: {e}"), &path));
                    invalid_files.insert(path.clone());
                }
            }
            on_disk.insert(path, text);
        }

        let mut project = Self { root, config, schema, diagrams, issues, invalid_files, config_text, on_disk, owned, moves: Default::default() };
        project.rebind_and_check_diagrams();
        Ok(project)
    }

    /// `ref`s matching a `@prior` name follow the rename; refs to missing tables are orphans.
    fn rebind_and_check_diagrams(&mut self) {
        let mut prior: BTreeMap<String, String> = BTreeMap::new();
        for (q, t) in &self.schema.tables {
            for a in t.annotations.iter().filter(|a| a.key() == Some("prior")) {
                prior.insert(format!("{}.{}", q.schema, a.value()), q.to_string());
            }
        }
        let tables: BTreeSet<String> = self.schema.tables.keys().map(|q| q.to_string()).collect();
        for (path, d) in &mut self.diagrams {
            for e in &mut d.entities {
                if !tables.contains(&e.table) {
                    if let Some(new) = prior.get(&e.table) {
                        e.table = new.clone();
                    } else {
                        self.issues.push(issue(Severity::Warning, "orphan-entity", crate::tr!("{} non esiste più nello Schema SQL", "{} no longer exists in the SQL Schema", e.table), path));
                    }
                }
            }
        }
    }

    /// Diagram entities whose table is not in the Schema SQL (views and other relations count).
    pub fn orphan_entities(&self) -> Vec<Issue> {
        let known: BTreeSet<String> = self.schema.tables.keys().map(|q| q.to_string()).chain(self.schema.opaque.iter().filter_map(|o| o.name.as_ref().map(|n| n.to_string()))).collect();
        let mut out = vec![];
        for (path, d) in &self.diagrams {
            for e in d.entities.iter().filter(|e| !known.contains(&e.table)) {
                let mut i = issue(Severity::Warning, "orphan-entity", crate::tr!("{} non esiste più nello Schema SQL", "{} no longer exists in the SQL Schema", e.table), path);
                i.object = Some(e.table.clone());
                out.push(i);
            }
        }
        out
    }

    /// An error when SQL files could not be read. Their objects are missing from the model: compared
    /// with anything, they would look removed.
    pub fn check_sql_files(&self) -> Result<(), String> {
        let bad: Vec<&str> = self.invalid_files.iter().filter(|p| p.ends_with(".sql")).map(String::as_str).collect();
        if bad.is_empty() {
            return Ok(());
        }
        Err(crate::tr!("File SQL non validi, da correggere prima: {}", "Invalid SQL files, to correct first: {}", bad.join(", ")))
    }

    /// Every file this Project owns, with its canonical content.
    pub fn render(&self) -> BTreeMap<String, String> {
        let mut files = layout::render_schema(&self.schema, &self.invalid_files);
        for (path, d) in &self.diagrams {
            files.insert(path.clone(), d.to_yaml());
        }
        let config_unchanged = Config::parse(&self.config_text).is_ok_and(|c| c == self.config);
        files.insert(CONFIG_FILE.into(), if config_unchanged { self.config_text.clone() } else { self.config.to_yaml() });
        files
    }

    /// Other environments, written by the next save. Gives back what puts the old ones in place again.
    pub(crate) fn set_environments(&mut self, environments: Vec<Environment>) -> (Config, String) {
        let old = (self.config.clone(), self.config_text.clone());
        self.config.environments = environments;
        self.config_text = self.config.environments_in(&self.config_text);
        old
    }

    pub(crate) fn restore_config(&mut self, (config, text): (Config, String)) {
        self.config = config;
        self.config_text = text;
    }

    /// Writes changed files atomically and removes files whose content moved elsewhere. A file is
    /// touched only if its disk content is still what this Project last read or wrote: anything
    /// changed outside meanwhile (editor, git, agent) is reported as a conflict and left alone.
    /// Invalid files are never written or deleted.
    ///
    /// Content is never removed before it is written elsewhere: files that give nothing up are
    /// written first, then the others, each after the files its content moves to, then the old files
    /// are deleted. If an SQL file could not be written, a file keeps what was going there, and what
    /// cannot be told to be dropped or written elsewhere (the same for diagram files); a later save
    /// does the rest. A file kept this way still loses the statements of the tables that were dropped.
    pub fn save(&mut self) -> Result<SaveReport, String> {
        let files = self.render();
        let rendered = Rendered::new(self.schema.dialect, &files);
        let saved = self.save_files(&files, &rendered);
        rendered.note_unwritten(&mut self.moves, &self.on_disk);
        saved
    }

    /// The writes and deletions of a save.
    fn save_files(&mut self, files: &BTreeMap<String, String>, rendered: &Rendered) -> Result<SaveReport, String> {
        let mut report = SaveReport::default();
        self.rename_case_only(files, &mut report)?;
        let mut writes = vec![];
        for (path, content) in files {
            if self.invalid_files.contains(path) {
                report.skipped.push(path.clone());
                continue;
            }
            if self.on_disk.get(path) == Some(content) {
                continue;
            }
            let disk = fs::read_to_string(self.root.join(path)).ok();
            if disk.as_ref() == Some(content) {
                self.on_disk.insert(path.clone(), content.clone());
                continue;
            }
            if disk != self.on_disk.get(path).cloned() {
                report.conflicts.push(path.clone());
                continue;
            }
            let leaving = disk.map(|old| rendered.leaving(&self.schema, &self.moves, path, &old)).unwrap_or_default();
            writes.push((leaving, path, content));
        }
        // Every conflict is known by now, so nothing has to be undone.
        let failed: BTreeSet<String> = report.conflicts.iter().chain(&report.skipped).cloned().collect();
        let failed_kinds: BTreeSet<bool> = failed.iter().map(|p| p.ends_with(".sql")).collect();
        let (mut pending, first): (Vec<_>, Vec<_>) = writes.into_iter().partition(|w| w.0.any);
        for (_, path, content) in first {
            self.write(path, content, &mut report)?;
        }
        // Whether everything a file gives up is safe: dropped, or in files that are written by now.
        let safe = |l: &Leaving, pending: &[(Leaving, &String, &String)]| !l.doubt && l.needs.iter().all(|n| !failed.contains(n) && !pending.iter().any(|w| w.1 == n));
        while !pending.is_empty() {
            let next = pending.iter().position(|w| safe(&w.0, &pending));
            // Nothing safe is left: without failures of their kind, files that need each other (two
            // tables that swap names) are written anyway, with failures they are kept.
            let Some(i) = next.or_else(|| pending.iter().position(|w| !failed_kinds.contains(&w.1.ends_with(".sql")))) else { break };
            let (_, path, content) = pending.remove(i);
            self.write(path, content, &mut report)?;
        }
        let mut held: Vec<String> = pending.iter().map(|w| w.1.clone()).collect();
        for path in self.stale(files) {
            let keep = failed_kinds.contains(&path.ends_with(".sql")) && !safe(&rendered.leaving(&self.schema, &self.moves, &path, &self.on_disk[&path]), &pending);
            if keep {
                held.push(path);
            } else {
                self.delete(&path, &mut report)?;
            }
        }
        // A file kept for some of its tables still loses the ones that were dropped.
        for path in held.iter().filter(|p| p.ends_with(".sql")) {
            let old = &self.on_disk[path];
            if let Some(content) = moves::without_dropped(&self.schema, &self.moves, path, old)
                && fs::read_to_string(self.root.join(path)).ok().as_ref() == Some(old)
            {
                self.write_text(path, &content, &mut report)?;
            }
        }
        if let Some(c) = files.get(CONFIG_FILE).filter(|_| !report.conflicts.iter().any(|p| p == CONFIG_FILE)) {
            self.config_text = c.clone();
        }
        Ok(report)
    }

    fn write(&mut self, path: &str, content: &str, report: &mut SaveReport) -> Result<(), String> {
        self.write_text(path, content, report)?;
        self.moves.written(self.schema.dialect, path, content);
        Ok(())
    }

    fn write_text(&mut self, path: &str, content: &str, report: &mut SaveReport) -> Result<(), String> {
        write_atomic(&self.root.join(path), content).map_err(|e| format!("{path}: {e}"))?;
        self.on_disk.insert(path.to_string(), content.to_string());
        self.owned.insert(path.to_string());
        report.written.push(path.to_string());
        Ok(())
    }

    /// Reads the folder again. The identities stay: undo still needs them.
    pub(crate) fn reopen(&self) -> Result<Self, String> {
        let mut fresh = Self::open(&self.root)?;
        fresh.moves = self.moves.clone();
        fresh.moves.reread(&fresh.schema, &fresh.diagrams.keys().cloned().collect(), &fresh.on_disk);
        Ok(fresh)
    }

    /// Files whose content is now rendered elsewhere.
    fn stale(&self, files: &BTreeMap<String, String>) -> Vec<String> {
        self.on_disk.keys().filter(|p| !files.contains_key(*p) && !self.invalid_files.contains(*p) && self.owned.contains(*p)).cloned().collect()
    }

    /// `Users.sql` → `users.sql` is a rename, not a write and a delete: where case is ignored the two
    /// are one file. The old content stays under the new name until the new one is written.
    fn rename_case_only(&mut self, files: &BTreeMap<String, String>, report: &mut SaveReport) -> Result<(), String> {
        for (old, new) in case_renames(&self.root, &self.stale(files), files) {
            // Changed outside: left where it is, and reported by the write or the delete.
            if fs::read_to_string(self.root.join(&old)).ok().as_ref() != self.on_disk.get(&old) {
                continue;
            }
            rename_file(&self.root, &old, &new)?;
            if let Some(text) = self.on_disk.remove(&old) {
                self.on_disk.insert(new.clone(), text);
            }
            self.moves.file_renamed(&old, &new);
            self.owned.remove(&old);
            self.owned.insert(new);
            report.deleted.push(old);
        }
        Ok(())
    }

    fn delete(&mut self, path: &str, report: &mut SaveReport) -> Result<(), String> {
        let full = self.root.join(path);
        let disk = fs::read_to_string(&full).ok();
        if disk.is_some() && disk.as_deref() != self.on_disk.get(path).map(String::as_str) {
            report.conflicts.push(path.to_string());
            return Ok(());
        }
        if disk.is_some() {
            fs::remove_file(&full).map_err(|e| format!("{path}: {e}"))?;
            remove_empty_dirs(&self.root, full.parent());
        }
        self.on_disk.remove(path);
        self.owned.remove(path);
        report.deleted.push(path.to_string());
        Ok(())
    }

    /// Files a save would write or delete that changed on disk since they were read: a save would
    /// skip them and write the rest. Callers that need all-or-nothing (the MCP server) check first.
    pub fn changed_on_disk(&self) -> Vec<String> {
        let files = self.render();
        let stale = self.on_disk.keys().filter(|p| !files.contains_key(*p) && !self.invalid_files.contains(*p) && self.owned.contains(*p));
        let to_write = files.iter().filter(|(p, c)| !self.invalid_files.contains(*p) && self.on_disk.get(*p) != Some(*c)).map(|(p, _)| p);
        stale
            .chain(to_write)
            .filter(|p| {
                let disk = fs::read_to_string(self.root.join(p)).ok();
                disk != self.on_disk.get(*p).cloned() && disk.as_deref() != files.get(*p).map(String::as_str)
            })
            .cloned()
            .collect()
    }

    /// Content of a file as last read or written by this Project (used to recognise its own writes).
    pub fn known_content(&self, path: &str) -> Option<&str> {
        self.on_disk.get(path).map(String::as_str)
    }
}

/// `text` without the byte order mark some editors put at the start of a file.
pub(crate) fn without_mark(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// The text of a file whose lines all end the Windows way, as Git checks it out there, with the line
/// ends it was committed with. In any other file a `\r` is part of a value, written by [`Project::save`].
fn unix_lines(text: &str) -> Cow<'_, str> {
    let windows = text.matches("\r\n").count();
    if windows > 0 && windows == text.matches('\n').count() { text.replace("\r\n", "\n").into() } else { text.into() }
}

/// Reads a project file as UTF-8. Unreadable or non-UTF-8 files become `invalid-file` issues (and
/// are never written), instead of making the whole Project fail to open.
fn read_text(p: &Path, path: &str, issues: &mut Vec<Issue>, invalid: &mut BTreeSet<String>) -> Option<String> {
    match fs::read(p).map_err(|e| e.to_string()).and_then(|b| String::from_utf8(b).map_err(|_| crate::lang::pick("non è UTF-8", "not UTF-8").to_string())) {
        Ok(t) => Some(t),
        Err(e) => {
            issues.push(issue(Severity::Error, "invalid-file", crate::tr!("File non leggibile: {e}", "File not readable: {e}"), path));
            invalid.insert(path.to_string());
            None
        }
    }
}

/// The `stale` files to rename, ignoring case, to a `wanted` one that no file is listed under.
pub(crate) fn case_renames(root: &Path, stale: &[String], wanted: &BTreeMap<String, String>) -> Vec<(String, String)> {
    wanted
        .keys()
        .filter(|new| !listed(root, new))
        .filter_map(|new| stale.iter().find(|old| old.to_lowercase() == new.to_lowercase()).map(|old| (old.clone(), new.clone())))
        .collect()
}

/// Whether `path` is on disk spelled exactly like this, also where the file system ignores case.
fn listed(root: &Path, path: &str) -> bool {
    path.split('/').try_fold(root.to_path_buf(), |dir, name| fs::read_dir(&dir).ok()?.flatten().any(|e| e.file_name() == name).then(|| dir.join(name))).is_some()
}

pub(crate) fn rename_file(root: &Path, old: &str, new: &str) -> Result<(), String> {
    let to = root.join(new);
    to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::rename(root.join(old), &to)).map_err(|e| format!("{old}: {e}"))?;
    remove_empty_dirs(root, root.join(old).parent());
    Ok(())
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.open-schema-tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)
}

fn remove_empty_dirs(root: &Path, mut dir: Option<&Path>) {
    while let Some(d) = dir {
        if d == root || d == root.join("schema") || d == root.join("diagrams") || fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}
