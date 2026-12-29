//! The baseline on disk: `.open-schema/baseline/<datasource>/{project,db}/` as canonical Schema SQL
//! folders (read back with the same parser) and `meta.yaml` (SPEC §5.2).

use super::Baseline;
use crate::datasource::{valid_id, Datasource};
use crate::model::Schema;
use crate::project::{layout, Config, Project, CONFIG_FILE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Which database a baseline was taken from: a datasource can be edited to point at another one.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", ts(rename = "BaselineSource"))]
pub struct Source {
    /// Empty, with port 0, for a file.
    pub host: String,
    pub port: u16,
    /// The path, for a file.
    pub database: String,
    /// `host:port` of the SSH tunnel: `localhost` behind two tunnels is two servers.
    #[serde(default)]
    pub ssh: Option<String>,
}

impl Source {
    pub fn of(ds: &Datasource) -> Self {
        if let Some(path) = &ds.path {
            return Self { host: String::new(), port: 0, database: path.clone(), ssh: None };
        }
        let ssh = ds.ssh.as_ref().map(|s| format!("{}:{}", s.host.to_lowercase(), s.port.unwrap_or(22)));
        Self { host: ds.host.to_lowercase(), port: ds.port, database: ds.database.clone(), ssh }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", ts(rename = "BaselineMeta"))]
pub struct Meta {
    /// When the baseline last changed (ISO 8601, UTC).
    pub synced_at: String,
    pub server_version: String,
    /// `None` in baselines written before it was stored: they are not used.
    #[serde(default)]
    pub source: Option<Source>,
}

impl Meta {
    /// Whether the baseline was taken from the database `ds` points at now.
    pub fn is_of(&self, ds: &Datasource) -> bool {
        self.source.as_ref() == Some(&Source::of(ds))
    }
}

pub fn dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err(crate::tr!("Id di datasource non valido: {id:?}", "Invalid datasource id: {id:?}"));
    }
    Ok(root.join(".open-schema/baseline").join(id))
}

fn read_side(dir: &Path) -> Option<Schema> {
    let p = Project::open(dir).ok()?;
    p.invalid_files.is_empty().then_some(p.schema)
}

/// `None` when there is no baseline yet, or it cannot be read (then the next compare is two-way).
pub fn load(root: &Path, id: &str) -> Result<Option<(Baseline, Meta)>, String> {
    let d = dir(root, id)?;
    let meta: Option<Meta> = fs::read_to_string(d.join("meta.yaml")).ok().and_then(|t| serde_norway::from_str(&t).ok());
    let (Some(meta), Some(project), Some(db)) = (meta, read_side(&d.join("project")), read_side(&d.join("db"))) else {
        return Ok(None);
    };
    Ok(Some((Baseline { project, db }, meta)))
}

fn write_side(dir: &Path, s: &Schema) -> Result<(), String> {
    let mut files = layout::render_schema(s, &BTreeSet::new());
    files.insert(CONFIG_FILE.into(), Config { dialect: s.dialect, ..Config::new("baseline") }.to_yaml());
    for (path, text) in &files {
        let full = dir.join(path);
        if let Some(p) = full.parent() {
            fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        fs::write(&full, text).map_err(|e| format!("{}: {e}", full.display()))?;
    }
    Ok(())
}

/// Writes the whole baseline into a fresh folder, then swaps it in: a crash leaves the old one.
pub fn save(root: &Path, id: &str, b: &Baseline, meta: &Meta) -> Result<(), String> {
    let d = dir(root, id)?;
    let ignore = root.join(".open-schema/.gitignore");
    if !ignore.exists() {
        fs::create_dir_all(root.join(".open-schema")).map_err(|e| e.to_string())?;
        fs::write(&ignore, "*\n").map_err(|e| format!(".open-schema/.gitignore: {e}"))?;
    }
    let tmp = d.with_extension("tmp");
    let old = d.with_extension("old");
    let _ = fs::remove_dir_all(&tmp);
    write_side(&tmp.join("project"), &b.project)?;
    write_side(&tmp.join("db"), &b.db)?;
    fs::write(tmp.join("meta.yaml"), serde_norway::to_string(meta).expect("meta serializes")).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&old);
    if d.exists() {
        fs::rename(&d, &old).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    fs::rename(&tmp, &d).map_err(|e| format!("{}: {e}", d.display()))?;
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// Deletes the baseline of a datasource, if any.
pub fn remove(root: &Path, id: &str) -> Result<(), String> {
    let d = dir(root, id)?;
    match fs::remove_dir_all(&d) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", d.display())),
        _ => Ok(()),
    }
}

/// The baseline follows a datasource whose id changes; one left behind under the new id is replaced.
pub fn rename(root: &Path, old: &str, new: &str) -> Result<(), String> {
    let (from, to) = (dir(root, old)?, dir(root, new)?);
    remove(root, new)?;
    match fs::rename(&from, &to) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", from.display())),
        _ => Ok(()),
    }
}

/// Every stored baseline (datasource id → meta), e.g. to show "last Sync" per datasource.
pub fn list(root: &Path) -> BTreeMap<String, Meta> {
    let Ok(rd) = fs::read_dir(root.join(".open-schema/baseline")) else { return BTreeMap::new() };
    rd.flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|id| valid_id(id))
        .filter_map(|id| load(root, &id).ok().flatten().map(|(_, m)| (id, m)))
        .collect()
}
