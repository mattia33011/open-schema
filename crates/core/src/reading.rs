//! What a coding agent is reading now: a hint for whoever watches the diagram, never data. The MCP
//! server notes the tables it was asked about in `.open-schema/reading.json` (ignored by Git) and
//! the app, which watches the folder, outlines them for [`HOLD_MS`].

use crate::model::QName;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE: &str = ".open-schema/reading.json";
/// How long a table stays "being read" after it was asked for.
pub const HOLD_MS: u64 = 8000;

/// Milliseconds since the epoch.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Tables read less than [`HOLD_MS`] before `now`, with the milliseconds they have left. A missing
/// or damaged file is an empty list; a time in the future is not trusted.
pub fn current(root: &Path, now: u64) -> BTreeMap<String, u64> {
    let times: BTreeMap<String, u64> = fs::read_to_string(root.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    times.into_iter().filter_map(|(k, at)| Some((k, HOLD_MS.checked_sub(now.checked_sub(at)?)?))).filter(|(_, left)| *left > 0).collect()
}

/// Adds `tables` to the ones being read. Best effort: reading the Project must work where nothing
/// can be written, and the folder is there only once the app has opened the Project.
pub fn note<'a>(root: &Path, tables: impl IntoIterator<Item = &'a QName>, now: u64) {
    static ONE: Mutex<()> = Mutex::new(());
    let _guard = ONE.lock().unwrap_or_else(|e| e.into_inner()); // agents ask for several tables at once
    let path = root.join(FILE);
    let Some(dir) = path.parent().filter(|d| d.is_dir()) else { return };
    let mut times: BTreeMap<String, u64> = current(root, now).into_iter().map(|(k, left)| (k, now + left - HOLD_MS)).collect();
    let before = times.len();
    times.extend(tables.into_iter().map(|t| (t.to_string(), now)));
    if times.len() == before && !times.values().any(|t| *t == now) {
        return;
    }
    // Replaced in one step, so the app never reads half a file and a link is never followed.
    let write = || -> std::io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(serde_json::to_string(&times)?.as_bytes())?;
        tmp.persist(&path)?;
        Ok(())
    };
    let _ = write();
}
