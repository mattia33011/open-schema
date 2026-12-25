//! A Project folder: open, render, save (SPEC §2, §3.1).

pub mod config;
pub mod diagram;
pub mod layout;

use crate::model::*;
use crate::sql::{assemble, parse_file};
pub use config::Config;
pub use diagram::Diagram;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "open-schema.yaml";

/// Files `<name>.<dialect>.sql` are dialect overrides (milestone 6): never parsed as Postgres, never
/// rewritten or deleted.
const DIALECTS: &[&str] = &["mysql", "mariadb"];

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

fn is_dialect_override(path: &str) -> bool {
    let stem = path.trim_end_matches(".sql");
    DIALECTS.iter().any(|d| stem.ends_with(&format!(".{d}")))
}

fn issue(severity: Severity, code: &str, message: String, file: &str) -> Issue {
    Issue { severity, code: code.into(), message, file: Some(file.into()), line: None, object: None, fix: None }
}

impl Project {
    /// Creates `open-schema.yaml`, `schema/` and `diagrams/` in an existing or new folder.
    pub fn create(root: impl Into<PathBuf>, name: &str) -> Result<Self, String> {
        let root = root.into();
        if root.join(CONFIG_FILE).exists() {
            return Err(crate::tr!("{} contiene già un Progetto", "{} already contains a Project", root.display()));
        }
        fs::create_dir_all(root.join("schema")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("diagrams")).map_err(|e| e.to_string())?;
        fs::write(root.join(CONFIG_FILE), Config::new(name).to_yaml()).map_err(|e| e.to_string())?;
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
        for p in sql_files {
            let path = rel(&root, &p);
            if is_dialect_override(&path) {
                continue;
            }
            let Some(text) = read_text(&p, &path, &mut issues, &mut invalid_files) else { continue };
            match parse_file(&text) {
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
        let (schema, iss) = assemble(parsed);
        issues.extend(iss);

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

        let mut project = Self { root, config, schema, diagrams, issues, invalid_files, config_text, on_disk, owned };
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

    /// Writes changed files atomically and removes files whose content moved elsewhere. A file is
    /// touched only if its disk content is still what this Project last read or wrote: anything
    /// changed outside meanwhile (editor, git, agent) is reported as a conflict and left alone.
    /// Invalid files are never written or deleted.
    pub fn save(&mut self) -> Result<SaveReport, String> {
        let files = self.render();
        let mut report = SaveReport::default();
        let lower: BTreeSet<String> = files.keys().map(|p| p.to_lowercase()).collect();
        let stale: Vec<String> = self
            .on_disk
            .keys()
            .filter(|p| !files.contains_key(*p) && !self.invalid_files.contains(*p) && self.owned.contains(*p))
            .cloned()
            .collect();
        // On case-insensitive file systems `Users.sql` and `users.sql` are one file: remove the old
        // spelling before writing the new one, or the delete would remove what was just written.
        let (colliding, other): (Vec<String>, Vec<String>) = stale.into_iter().partition(|p| lower.contains(&p.to_lowercase()));
        for path in colliding {
            self.delete(&path, &mut report)?;
        }
        for (path, content) in &files {
            if self.invalid_files.contains(path) {
                report.skipped.push(path.clone());
                continue;
            }
            if self.on_disk.get(path) == Some(content) {
                continue;
            }
            let full = self.root.join(path);
            let disk = fs::read_to_string(&full).ok();
            if disk.as_ref() == Some(content) {
                self.on_disk.insert(path.clone(), content.clone());
                continue;
            }
            if disk != self.on_disk.get(path).cloned() {
                report.conflicts.push(path.clone());
                continue;
            }
            write_atomic(&full, content).map_err(|e| format!("{path}: {e}"))?;
            self.on_disk.insert(path.clone(), content.clone());
            self.owned.insert(path.clone());
            report.written.push(path.clone());
        }
        for path in other {
            self.delete(&path, &mut report)?;
        }
        if let Some(c) = files.get(CONFIG_FILE).filter(|_| !report.conflicts.iter().any(|p| p == CONFIG_FILE)) {
            self.config_text = c.clone();
        }
        Ok(report)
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
