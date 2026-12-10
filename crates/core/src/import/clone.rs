//! What a freshly cloned repository holds: an open-schema Project, or else DbSchema models to import.

use crate::project::CONFIG_FILE;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Folders never searched: not the user's files, or huge.
const SKIP: [&str; 4] = ["node_modules", "target", "vendor", "dist"];
const PROJECT_DEPTH: usize = 3;
const DBS_DEPTH: usize = 8;
/// A repository with more models than this is not one the user wants to pick from a list.
const MAX_DBS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CloneScan {
    /// The Project folder (the shallowest one), if the repository has one.
    pub project: Option<PathBuf>,
    /// `.dbs` files (absolute paths, sorted), only looked for when there is no Project.
    pub dbs: Vec<PathBuf>,
    /// More Projects than the one in `project` (shallowest first, that one included).
    pub projects: Vec<PathBuf>,
}

fn visible_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && !SKIP.contains(&n.as_str())
        })
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// Breadth-first, so the shallowest match comes first. Symlinks are not followed (`file_type` of the entry).
fn walk(root: &Path, depth: usize, mut hit: impl FnMut(&Path) -> bool) {
    let mut level = vec![root.to_path_buf()];
    for d in 0..=depth {
        let mut next = vec![];
        for dir in &level {
            if hit(dir) {
                return;
            }
            if d < depth {
                next.extend(visible_dirs(dir));
            }
        }
        level = next;
    }
}

/// Looks for a Project (`open-schema.yaml`) in `root` and its subfolders; if none, for `.dbs` files.
pub fn scan_clone(root: &Path) -> CloneScan {
    let mut projects = vec![];
    walk(root, PROJECT_DEPTH, |d| {
        if d.join(CONFIG_FILE).is_file() {
            projects.push(d.to_path_buf());
        }
        false
    });
    if !projects.is_empty() {
        return CloneScan { project: Some(projects[0].clone()), dbs: vec![], projects };
    }
    let mut dbs = vec![];
    walk(root, DBS_DEPTH, |d| {
        let mut here: Vec<PathBuf> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dbs")))
            .collect();
        here.sort();
        dbs.extend(here);
        dbs.len() >= MAX_DBS
    });
    dbs.truncate(MAX_DBS);
    CloneScan { project: None, dbs, projects: vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    #[test]
    fn project_wins_over_dbs_and_the_shallowest_is_first() {
        let t = tempfile::tempdir().unwrap();
        touch(t.path(), "a/b/open-schema.yaml");
        touch(t.path(), "z/open-schema.yaml");
        touch(t.path(), "model.dbs");
        let s = scan_clone(t.path());
        assert_eq!(s.project, Some(t.path().join("z")));
        assert_eq!(s.projects, [t.path().join("z"), t.path().join("a/b")]);
        assert!(s.dbs.is_empty());
        touch(t.path(), "open-schema.yaml");
        assert_eq!(scan_clone(t.path()).project, Some(t.path().to_path_buf()));
    }

    #[test]
    fn without_a_project_dbs_files_are_listed_skipping_hidden_and_vendor_folders() {
        let t = tempfile::tempdir().unwrap();
        for f in ["m1.dbs", "db/m2.DBS", "db/readme.md", ".git/x.dbs", "node_modules/y.dbs", ".hidden/z.dbs"] {
            touch(t.path(), f);
        }
        let s = scan_clone(t.path());
        assert_eq!(s.project, None);
        assert_eq!(s.dbs, [t.path().join("m1.dbs"), t.path().join("db/m2.DBS")]);
        assert_eq!(scan_clone(tempfile::tempdir().unwrap().path()), CloneScan::default());
    }
}
