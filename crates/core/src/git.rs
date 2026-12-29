//! Git of the system around a Project folder (SPEC §3.8, no semantic merge).
//!
//! Every call runs the `git` found on the PATH with separate arguments (never a shell), `--` before
//! any path, no terminal prompt and C locale. No credential is ever handled: what the user's Git is
//! set up to do (helper, ssh agent) is what happens. Nothing here discards work: there is no
//! `reset --hard`, `clean`, `push --force` or `checkout -- .`; the only commands that rewrite the
//! working tree are a merge, a stash round trip, and a conflict resolution the user picked per file.

use crate::model::Schema;
use crate::ops::State;
use crate::project::{CONFIG_FILE, Project};
use crate::review::{self, Change, ReviewItem, Target};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path};
use std::process::{Command, Output, Stdio};

/// Message of the stash taken before a pull: it is how the stash is found again.
const STASH_TAG: &str = "open-schema: before pull";
/// What a commit stages: the Project's own files.
const TRACKED: [&str; 3] = ["schema", "diagrams", CONFIG_FILE];

type Res<T> = Result<T, String>;

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    // No fsmonitor hook (a repository's own config would run it on every status), no optional locks
    // (a status must not make a concurrent merge or commit fail).
    c.arg("--no-optional-locks").arg("-C").arg(dir).args(["-c", "core.fsmonitor=false"]).args(args).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C").stdin(Stdio::null());
    c
}

fn run(dir: &Path, args: &[&str]) -> Res<Output> {
    let mut c = command(dir, args);
    // Only these transports: a pasted `ext::…` URL would run a command.
    c.env("GIT_ALLOW_PROTOCOL", "file:git:http:https:ssh");
    c.output().map_err(|e| crate::tr!("git non trovato o non eseguibile: {e}", "git not found or not executable: {e}"))
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn failure(args: &[&str], o: &Output) -> String {
    let err = String::from_utf8_lossy(&o.stderr);
    let err = if err.trim().is_empty() { String::from_utf8_lossy(&o.stdout) } else { err };
    format!("git {}: {}", args.first().unwrap_or(&""), err.trim())
}

/// Stdout of a command that must succeed.
fn ok(dir: &Path, args: &[&str]) -> Res<String> {
    let o = run(dir, args)?;
    if o.status.success() { Ok(text(&o)) } else { Err(failure(args, &o)) }
}

/// A pathspec for exactly this path from the repository top, whatever the working folder.
fn top(path: &str) -> String {
    format!(":(top,literal){path}")
}

/// `.git` of a work tree is never reachable from a pathspec; this keeps hostile values from
/// becoming options or leaving the repository.
fn safe_arg(v: &str, what: &str) -> Res<()> {
    if v.is_empty() || v.starts_with('-') || v.chars().any(char::is_control) {
        return Err(crate::tr!("{what} non valido: {v:?}", "Invalid {what}: {v:?}"));
    }
    Ok(())
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// From the repository top.
    pub path: String,
    /// Git's two-letter code: `UU` both changed, `AA` both added, `DU`/`UD` deleted by one side…
    pub code: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInfo {
    pub installed: bool,
    pub repo: bool,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    /// Git is there, the folder is a repository and Git knows who commits.
    pub configured: bool,
    /// `None` when detached or before the first commit's branch exists.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub remotes: Vec<String>,
    /// Project files with changes not committed (from the repository top), untracked ones included.
    pub changed: Vec<String>,
    pub conflicts: Vec<Conflict>,
    /// A merge is in progress.
    pub merging: bool,
    /// Changes set aside by a pull are waiting to be applied again.
    pub stash: bool,
}

/// One line of `git status --porcelain=v2`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub x: char,
    pub y: char,
    pub unmerged: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<Entry>,
}

/// Parses `git status --porcelain=v2 -z --branch` (ignored files are not asked for, and skipped).
pub fn parse_status(raw: &[u8]) -> Res<Status> {
    let text = std::str::from_utf8(raw).map_err(|_| crate::lang::pick("Percorso non UTF-8 nel repository: non gestito", "Path that is not UTF-8 in the repository: not supported").to_string())?;
    let mut st = Status::default();
    let mut records = text.split('\0');
    let bad = |r: &str| crate::tr!("Stato Git non riconosciuto: {r:?}", "Unknown Git status: {r:?}");
    while let Some(rec) = records.next() {
        if let Some(h) = rec.strip_prefix("# ") {
            let (key, value) = h.split_once(' ').unwrap_or((h, ""));
            match key {
                "branch.head" => st.branch = (value != "(detached)").then(|| value.to_string()),
                "branch.upstream" => st.upstream = Some(value.to_string()),
                "branch.ab" => {
                    let (a, b) = value.split_once(' ').ok_or_else(|| bad(rec))?;
                    st.ahead = a.strip_prefix('+').and_then(|n| n.parse().ok()).ok_or_else(|| bad(rec))?;
                    st.behind = b.strip_prefix('-').and_then(|n| n.parse().ok()).ok_or_else(|| bad(rec))?;
                }
                _ => {}
            }
            continue;
        }
        // Number of space-separated fields before the path, per record type.
        let (fields, unmerged) = match rec.chars().next() {
            None | Some('!') => continue,
            Some('?') => {
                let path = rec.strip_prefix("? ").filter(|p| !p.is_empty()).ok_or_else(|| bad(rec))?;
                st.entries.push(Entry { path: path.to_string(), x: '?', y: '?', unmerged: false });
                continue;
            }
            Some('1') => (9, false),
            Some('2') => (10, false),
            Some('u') => (11, true),
            Some(_) => return Err(bad(rec)),
        };
        let parts: Vec<&str> = rec.splitn(fields, ' ').collect();
        if parts.len() != fields || parts[fields - 1].is_empty() {
            return Err(bad(rec));
        }
        let mut xy = parts[1].chars();
        let (Some(x), Some(y), None) = (xy.next(), xy.next(), xy.next()) else { return Err(bad(rec)) };
        st.entries.push(Entry { path: parts[fields - 1].to_string(), x, y, unmerged });
        if rec.starts_with('2') {
            records.next(); // the original path of a rename
        }
    }
    Ok(st)
}

fn status(dir: &Path) -> Res<Status> {
    parse_status(ok_bytes(dir, &["status", "--porcelain=v2", "-z", "--branch"])?.as_slice())
}

fn ok_bytes(dir: &Path, args: &[&str]) -> Res<Vec<u8>> {
    let o = run(dir, args)?;
    if o.status.success() { Ok(o.stdout) } else { Err(failure(args, &o)) }
}

fn merging(dir: &Path) -> bool {
    run(dir, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok_and(|o| o.status.success())
}

fn stash_index(dir: &Path) -> Option<usize> {
    let list = ok(dir, &["stash", "list", "--format=%gs"]).ok()?;
    list.lines().position(|l| l.ends_with(STASH_TAG))
}

fn conflicts_of(st: &Status) -> Vec<Conflict> {
    st.entries.iter().filter(|e| e.unmerged).map(|e| Conflict { path: e.path.clone(), code: format!("{}{}", e.x, e.y) }).collect()
}

/// Entries inside the Project's own files: other files of the repository are not this app's business
/// (they never make a pull "dirty", and a commit never takes them).
fn in_project<'a>(dir: &Path, st: &'a Status) -> Vec<&'a Entry> {
    let prefix = ok(dir, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let inside = |path: &str| {
        TRACKED.iter().any(|t| {
            let p = format!("{prefix}{t}");
            // An untracked folder is listed as one entry, `dir/`: it may hold the Project.
            path == p || path.starts_with(&format!("{p}/")) || (path.ends_with('/') && p.starts_with(path))
        })
    };
    st.entries.iter().filter(|e| e.unmerged || inside(&e.path)).collect()
}

/// What the app needs to know about Git for this Project folder. Never fails: anything missing is
/// just reported as missing.
pub fn info(dir: &Path) -> GitInfo {
    let mut i = GitInfo { installed: Command::new("git").arg("--version").stdin(Stdio::null()).output().is_ok_and(|o| o.status.success()), ..GitInfo::default() };
    if !i.installed {
        return i;
    }
    i.repo = ok(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|v| v == "true");
    let config = |k: &str| ok(dir, &["config", k]).ok().filter(|v| !v.is_empty());
    i.user_name = config("user.name");
    i.user_email = config("user.email");
    i.configured = i.repo && i.user_name.is_some() && i.user_email.is_some();
    if !i.repo {
        return i;
    }
    i.remotes = ok(dir, &["remote"]).unwrap_or_default().lines().map(str::to_string).collect();
    if let Ok(st) = status(dir) {
        i.conflicts = conflicts_of(&st);
        i.changed = in_project(dir, &st).iter().map(|e| e.path.clone()).collect();
        (i.branch, i.upstream, i.ahead, i.behind) = (st.branch, st.upstream, st.ahead, st.behind);
    }
    i.merging = merging(dir);
    i.stash = stash_index(dir).is_some();
    i
}

/// Project files (schema, diagrams, settings) that Git ignores: a commit would not hold them.
pub fn ignored(dir: &Path) -> Res<Vec<String>> {
    let mut args = vec!["ls-files", "--others", "--ignored", "--exclude-standard", "-z", "--"];
    args.extend(TRACKED);
    let raw = String::from_utf8(ok_bytes(dir, &args)?).map_err(|_| crate::lang::pick("Percorso non UTF-8 nel repository: non gestito", "Path that is not UTF-8 in the repository: not supported").to_string())?;
    Ok(raw.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// Gets what the remote has, without touching the working tree.
pub fn fetch(dir: &Path) -> Res<()> {
    ok(dir, &["fetch", "--quiet"]).map(|_| ())
}

/// Where a pull ended up.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PullOutcome {
    UpToDate,
    Merged,
    /// Local changes, and the caller did not allow setting them aside: nothing was done.
    Dirty,
    Conflicts { files: Vec<Conflict> },
}

/// Brings in what the upstream has. Local changes are never overwritten: without `stash` they stop
/// the pull (`Dirty`, the caller offers to commit or to set them aside); with it they are stashed,
/// the upstream is merged, and the stash is applied again. A conflict leaves the merge open for
/// `resolve`/`finish_merge`, and the stash (if any) kept until it is applied again.
pub fn pull(dir: &Path, stash: bool) -> Res<PullOutcome> {
    let before = status(dir)?;
    if merging(dir) || !conflicts_of(&before).is_empty() {
        return Err(crate::lang::pick("C'è già un'unione in corso: risolvi i conflitti o annullala", "A merge is already in progress: resolve the conflicts or abort it").into());
    }
    if before.upstream.is_none() {
        return Err(crate::lang::pick("Il ramo non ha un ramo remoto da cui prendere le modifiche", "The branch has no remote branch to pull from").into());
    }
    let local = in_project(dir, &before);
    let dirty = !local.is_empty();
    let specs: Vec<String> = local.iter().map(|e| top(&e.path)).collect();
    if dirty && !stash {
        return Ok(PullOutcome::Dirty);
    }
    fetch(dir)?;
    if ok(dir, &["rev-list", "--count", "HEAD..@{u}"])? == "0" {
        return Ok(PullOutcome::UpToDate);
    }
    if dirty {
        // Only the Project's files: whatever else the repository holds stays where it is.
        let mut args = vec!["stash", "push", "--include-untracked", "-m", STASH_TAG, "--"];
        args.extend(specs.iter().map(String::as_str));
        ok(dir, &args)?;
    }
    let args = ["merge", "--no-edit", "@{u}"];
    let o = run(dir, &args)?;
    if !o.status.success() {
        let found = conflicts_of(&status(dir)?);
        if !found.is_empty() {
            return Ok(PullOutcome::Conflicts { files: found });
        }
        let note = if dirty { crate::lang::pick(" Le tue modifiche sono al sicuro nello stash di Git.", " Your changes are safe in Git's stash.") } else { "" };
        return Err(format!("{}.{note}", failure(&args, &o)));
    }
    if dirty { stash_apply(dir) } else { Ok(PullOutcome::Merged) }
}

/// Applies the stash a pull took, and drops it once it applied cleanly; on conflicts it stays.
pub fn stash_apply(dir: &Path) -> Res<PullOutcome> {
    let n = stash_index(dir).ok_or(crate::lang::pick("Nessuna modifica messa da parte da riapplicare", "No changes set aside to reapply"))?;
    let entry = format!("stash@{{{n}}}");
    let o = run(dir, &["stash", "apply", &entry])?;
    let found = conflicts_of(&status(dir)?);
    if !found.is_empty() {
        std::fs::write(applying_marker(dir)?, "").map_err(|e| e.to_string())?;
        return Ok(PullOutcome::Conflicts { files: found });
    }
    if !o.status.success() {
        return Err(crate::tr!("{} Le modifiche restano nello stash di Git.", "{} The changes stay in Git's stash.", failure(&["stash apply"], &o)));
    }
    ok(dir, &["stash", "drop", &entry])?;
    Ok(PullOutcome::Merged)
}

/// Present while the conflicts of an applied stash are being resolved: it tells that conflict apart
/// from any other (a cherry-pick, a rebase) when the stash is dropped.
fn applying_marker(dir: &Path) -> Res<std::path::PathBuf> {
    let rel = ok(dir, &["rev-parse", "--git-path", "open-schema-stash-applying"])?;
    Ok(dir.join(rel))
}

/// After the last conflict of an applied stash, the stash has done its job.
fn settle_stash(dir: &Path, merge: bool) -> Res<()> {
    let marker = applying_marker(dir)?;
    if merge || !marker.exists() || !conflicts_of(&status(dir)?).is_empty() {
        return Ok(());
    }
    if let Some(n) = stash_index(dir) {
        ok(dir, &["stash", "drop", &format!("stash@{{{n}}}")])?;
    }
    std::fs::remove_file(marker).map_err(|e| e.to_string())
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    /// What the user has locally.
    Mine,
    /// What came from the other side.
    Theirs,
}

/// Resolves one conflicted file by keeping one side whole, then marks it resolved. When this was
/// the last conflict of an applied stash, the stash is dropped.
pub fn resolve(dir: &Path, path: &str, side: Side) -> Res<()> {
    let st = status(dir)?;
    let found = conflicts_of(&st);
    let c = found.iter().find(|c| c.path == path).ok_or_else(|| crate::tr!("{path} non è in conflitto", "{path} is not in conflict"))?;
    let merge = merging(dir);
    // In a merge the local side is `ours`; in an applied stash it is the stash, `theirs`.
    let ours = (side == Side::Mine) == merge;
    let (flag, missing) = if ours { ("--ours", ["DU", "UA", "DD"]) } else { ("--theirs", ["UD", "AU", "DD"]) };
    let spec = top(path);
    if missing.contains(&c.code.as_str()) {
        ok(dir, &["rm", "-q", "--", &spec])?;
    } else {
        ok(dir, &["checkout", flag, "--", &spec])?;
        ok(dir, &["add", "--", &spec])?;
    }
    settle_stash(dir, merge)
}

/// Hands one conflicted file to the merge tool the user configured in Git.
pub fn resolve_with_tool(dir: &Path, path: &str) -> Res<()> {
    let found = conflicts_of(&status(dir)?);
    let c = found.iter().find(|c| c.path == path).ok_or_else(|| crate::tr!("{path} non è in conflitto", "{path} is not in conflict"))?;
    // Delete/modify conflicts make the tool ask on a terminal and leave `_BASE_`/`_LOCAL_` files in the Project.
    if !["UU", "AA"].contains(&c.code.as_str()) {
        return Err(crate::lang::pick("Questo conflitto (file eliminato da un lato) si risolve con Mia o Loro", "This conflict (file deleted on one side) is resolved with Mine or Theirs").into());
    }
    ok(dir, &["-c", "mergetool.keepBackup=false", "mergetool", "--no-prompt", "--", &top(path)])?;
    settle_stash(dir, merging(dir))
}

/// Concludes a merge whose conflicts are all resolved.
pub fn finish_merge(dir: &Path) -> Res<()> {
    if !merging(dir) {
        return Err(crate::lang::pick("Nessuna unione in corso", "No merge in progress").into());
    }
    if !conflicts_of(&status(dir)?).is_empty() {
        return Err(crate::lang::pick("Restano file in conflitto", "There are still files in conflict").into());
    }
    ok(dir, &["commit", "--no-edit"]).map(|_| ())
}

/// Gives up a merge in progress and goes back to before it. Local changes taken into the merge
/// are restored by Git.
pub fn abort_merge(dir: &Path) -> Res<()> {
    if !merging(dir) {
        return Err(crate::lang::pick("Nessuna unione in corso", "No merge in progress").into());
    }
    ok(dir, &["merge", "--abort"]).map(|_| ())
}

/// Commit message trailer naming the agents behind the changes (SPEC §7.4).
pub fn trailer(assisted: &[String]) -> Option<String> {
    let names: Vec<String> = assisted.iter().map(|a| a.chars().filter(|c| !c.is_control()).collect::<String>()).filter(|a| !a.trim().is_empty()).collect();
    (!names.is_empty()).then(|| format!("AI-Assisted: {}", names.join(", ")))
}

/// Commits the Project's files (new, changed, deleted) and nothing else the user may have staged.
/// `assisted` adds the `AI-Assisted` trailer. Returns the new commit's short id.
pub fn commit(dir: &Path, message: &str, assisted: &[String]) -> Res<String> {
    let message = message.trim();
    if message.is_empty() {
        return Err(crate::lang::pick("Il messaggio del commit è vuoto", "The commit message is empty").into());
    }
    if merging(dir) {
        return Err(crate::lang::pick("Un'unione è in corso: concludila prima", "A merge is in progress: finish it first").into());
    }
    let full = match trailer(assisted) {
        Some(t) => format!("{message}\n\n{t}"),
        None => message.to_string(),
    };
    // A folder that does not exist (no diagrams yet) is not an error.
    let existing: Vec<&str> = TRACKED.iter().copied().filter(|p| dir.join(p).exists() || ok(dir, &["ls-files", "--", p]).is_ok_and(|v| !v.is_empty())).collect();
    if !existing.is_empty() {
        // Never `add -A --` alone: without paths it stages everything.
        let mut add = vec!["add", "-A", "--"];
        add.extend(&existing);
        ok(dir, &add)?;
    }
    // Exactly the Project files staged now: anything else the user staged stays out of the commit.
    let mut diff = vec!["diff", "--cached", "--name-only", "-z", "--no-renames", "--"];
    diff.extend(TRACKED);
    let staged = ok_bytes(dir, &diff)?;
    let staged = String::from_utf8(staged).map_err(|_| crate::lang::pick("Percorso non UTF-8 nel repository: non gestito", "Path that is not UTF-8 in the repository: not supported").to_string())?;
    let specs: Vec<String> = staged.split('\0').filter(|p| !p.is_empty()).map(top).collect();
    if specs.is_empty() {
        return Err(crate::lang::pick("Nessuna modifica del Progetto da committare", "No Project changes to commit").into());
    }
    let mut args = vec!["commit", "-m", &full, "--"];
    args.extend(specs.iter().map(String::as_str));
    ok(dir, &args)?;
    ok(dir, &["rev-parse", "--short", "HEAD"])
}

/// Where a push ended up.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PushOutcome {
    Pushed,
    /// The remote has commits the local branch lacks: pull, then push again.
    Rejected,
}

/// Pushes the current branch, never forced. Without an upstream the branch is published to the one
/// remote there is (and becomes its upstream).
pub fn push(dir: &Path) -> Res<PushOutcome> {
    let st = status(dir)?;
    let branch = st.branch.as_deref().ok_or(crate::lang::pick("Nessun ramo da inviare (HEAD staccato)", "No branch to push (detached HEAD)"))?;
    safe_arg(branch, crate::lang::pick("Nome del ramo", "branch name"))?;
    let args: Vec<String> = if st.upstream.is_some() {
        vec!["push".into()]
    } else {
        let remotes = ok(dir, &["remote"])?;
        let mut it = remotes.lines();
        // (a remote named like an option is refused below)
        let remote = match (it.next(), it.next()) {
            (Some(r), None) => r,
            (None, _) => return Err(crate::lang::pick("Nessun remoto configurato", "No remote configured").into()),
            _ => return Err(crate::lang::pick("Più remoti configurati: imposta il ramo remoto con Git", "More than one remote configured: set the remote branch with Git").into()),
        };
        safe_arg(remote, crate::lang::pick("Nome del remoto", "remote name"))?;
        vec!["push".into(), "-u".into(), remote.into(), branch.into()]
    };
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = run(dir, &refs)?;
    if o.status.success() {
        return Ok(PushOutcome::Pushed);
    }
    if String::from_utf8_lossy(&o.stderr).contains("[rejected]") {
        return Ok(PushOutcome::Rejected);
    }
    Err(failure(&refs, &o))
}

/// `git clone` of a URL (or path) into a new or empty folder.
pub fn clone(url: &str, into: &Path) -> Res<()> {
    safe_arg(url, "URL")?;
    let parent = into.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = into.file_name().and_then(|n| n.to_str()).ok_or(crate::lang::pick("Cartella di destinazione non valida", "Invalid destination folder"))?;
    safe_arg(name, crate::lang::pick("Cartella", "folder"))?;
    ok(parent, &["clone", "--quiet", "--", url, name]).map(|_| ())
}

/// What a remote repository holds, seen before cloning it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteScan {
    /// `open-schema.yaml` at the top: the repository is a Project.
    pub project: bool,
    /// Folders that hold an `open-schema.yaml` below the top.
    pub projects: Vec<String>,
    /// How many `.dbs` models (DbSchema) it holds.
    pub dbs: usize,
}

/// Looks into a repository without a work tree: a shallow, blob-less clone of the latest commit
/// into a temporary folder, then only the list of its files. An empty repository holds nothing.
pub fn probe(url: &str) -> Res<RemoteScan> {
    safe_arg(url, "URL")?;
    let tmp = tempfile::tempdir().map_err(|e| crate::tr!("Cartella temporanea non creata: {e}", "Temporary folder not created: {e}"))?;
    ok(tmp.path(), &["clone", "--quiet", "--no-checkout", "--depth", "1", "--filter=blob:none", "--", url, "r"])?;
    let Ok(list) = ok_bytes(&tmp.path().join("r"), &["ls-tree", "-r", "-z", "--name-only", "HEAD"]) else { return Ok(RemoteScan::default()) };
    let mut out = RemoteScan::default();
    for path in list.split(|b| *b == 0).filter_map(|b| std::str::from_utf8(b).ok()) {
        if path == "open-schema.yaml" {
            out.project = true;
        } else if let Some(dir) = path.strip_suffix("/open-schema.yaml") {
            out.projects.push(dir.to_string());
        } else if path.ends_with(".dbs") {
            out.dbs += 1;
        }
    }
    Ok(out)
}

/// Makes the folder a repository (if it is not) and adds `origin` (if it has none).
pub fn init(dir: &Path, remote: Option<&str>) -> Res<()> {
    if let Some(u) = remote {
        safe_arg(u, "URL")?;
    }
    if !ok(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|v| v == "true") {
        ok(dir, &["init", "--quiet"])?;
    }
    if let Some(u) = remote {
        if ok(dir, &["remote"])?.lines().any(|r| r == "origin") {
            return Err(crate::lang::pick("Il remoto origin esiste già", "The remote origin already exists").into());
        }
        ok(dir, &["remote", "add", "origin", "--", u])?;
    }
    Ok(())
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefInfo {
    /// What to pass back to `diff`: a branch name or a commit id.
    pub name: String,
    /// `branch`, `remote` or `commit`.
    pub kind: String,
    /// The commit's subject.
    pub detail: String,
}

/// Branches and the latest commits, to pick what to compare with.
pub fn refs(dir: &Path) -> Res<Vec<RefInfo>> {
    let mut out = vec![];
    let list = ok(dir, &["for-each-ref", "--format=%(refname:short)%09%(refname)%09%(subject)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    for l in list.lines() {
        let mut p = l.splitn(3, '\t');
        let (Some(name), Some(full), Some(subject)) = (p.next(), p.next(), p.next()) else { continue };
        if full.ends_with("/HEAD") {
            continue;
        }
        out.push(RefInfo { name: name.into(), kind: if full.starts_with("refs/heads/") { "branch" } else { "remote" }.into(), detail: subject.into() });
    }
    let log = ok(dir, &["log", "-n", "30", "--format=%h%x09%s"]).unwrap_or_default();
    for l in log.lines() {
        if let Some((id, subject)) = l.split_once('\t') {
            out.push(RefInfo { name: id.into(), kind: "commit".into(), detail: subject.into() });
        }
    }
    Ok(out)
}

/// The Project as it was at a commit or branch (`None` before the first commit).
pub fn state_at(dir: &Path, rev: Option<&str>) -> Res<State> {
    let Some(p) = rev.map(|r| project_at(dir, r)).transpose()?.flatten() else { return Ok(State::default()) };
    Ok(State { dialect: p.schema.dialect, tables: p.schema.tables, opaque: p.schema.opaque, diagrams: p.diagrams })
}

/// The Schema SQL as it was at a commit or branch, to write a script from it: an error when a file
/// could not be read.
pub fn schema_at(dir: &Path, rev: &str) -> Res<Schema> {
    let Some(p) = project_at(dir, rev)? else { return Ok(Schema::default()) };
    p.check_sql_files().map_err(|e| format!("{rev}: {e}"))?;
    Ok(Schema { dialect: p.schema.dialect, tables: p.schema.tables, opaque: p.schema.opaque, ..Schema::default() })
}

/// `None` when the commit has no Project.
fn project_at(dir: &Path, rev: &str) -> Res<Option<Project>> {
    safe_arg(rev, crate::lang::pick("Riferimento", "reference"))?;
    let oid = ok(dir, &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")]).map_err(|_| crate::tr!("Riferimento Git sconosciuto: {rev}", "Unknown Git reference: {rev}"))?;
    let prefix = ok(dir, &["rev-parse", "--show-prefix"])?;
    let mut args = vec!["ls-tree", "-r", "-z", "--name-only", oid.as_str(), "--"];
    args.extend(TRACKED);
    let listing = String::from_utf8(ok_bytes(dir, &args)?).map_err(|_| crate::lang::pick("Percorso non UTF-8 nel repository: non gestito", "Path that is not UTF-8 in the repository: not supported").to_string())?;
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    for rel in listing.split('\0').filter(|p| !p.is_empty()) {
        // Paths come from the repository, still never write outside the folder.
        if Path::new(rel).components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(crate::tr!("Percorso non valido nel repository: {rel}", "Invalid path in the repository: {rel}"));
        }
        // `ls-tree` lists from the working folder; `show` wants the path from the top.
        let content = ok_bytes(dir, &["show", &format!("{oid}:{prefix}{rel}")])?;
        let to = tmp.path().join(rel);
        std::fs::create_dir_all(to.parent().expect("under the folder")).map_err(|e| e.to_string())?;
        std::fs::File::create(&to).and_then(|mut f| f.write_all(&content)).map_err(|e| format!("{rel}: {e}"))?;
    }
    if !tmp.path().join(CONFIG_FILE).is_file() {
        return Ok(None);
    }
    Project::open(tmp.path()).map(Some)
}

/// What differs between the open Project and a commit or branch.
pub fn diff(dir: &Path, current: &State, rev: &str) -> Res<Vec<ReviewItem>> {
    review::diff(current, &state_at(dir, Some(rev))?)
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDraft {
    pub message: String,
    /// Agents behind marked changes: they become the `AI-Assisted` trailer.
    pub assisted_by: Vec<String>,
}

/// An English message from the semantic difference with HEAD: a summary line, then one line per
/// changed object (layout changes of a diagram count as one line per diagram).
pub fn draft(dir: &Path, current: &State) -> Res<CommitDraft> {
    let head = ok(dir, &["rev-parse", "--verify", "-q", "HEAD"]).ok();
    let items = review::diff(current, &state_at(dir, head.as_deref())?)?;
    Ok(CommitDraft { message: message_for(&items), assisted_by: review::assisted_by(current) })
}

fn verb(c: Change) -> &'static str {
    match c {
        Change::Added => "add",
        Change::Modified => "change",
        Change::Removed => "drop",
    }
}

/// The lines of a draft message for a list of changes.
pub fn message_for(items: &[ReviewItem]) -> String {
    const MAX: usize = 30;
    let mut lines = vec![];
    let mut diagrams = BTreeSet::new();
    for i in items {
        let what = match &i.target {
            Target::Table { .. } => format!("table {}", review::describe(&i.target)),
            Target::Object { object, .. } => format!("{object} {}", review::describe(&i.target)),
            Target::Column { .. } => format!("column {}", review::describe(&i.target)),
            Target::Constraint { .. } => format!("constraint {}", review::describe(&i.target)),
            Target::ForeignKey { .. } => format!("foreign key {}", review::describe(&i.target)),
            Target::Index { .. } => format!("index {}", review::describe(&i.target)),
            Target::Diagram { path } | Target::Entity { path, .. } | Target::Area { path, .. } | Target::Note { path, .. } => {
                diagrams.insert(path.clone());
                continue;
            }
        };
        lines.push(format!("{} {what}", verb(i.change)));
    }
    lines.extend(diagrams.into_iter().map(|d| format!("update diagram {d}")));
    if lines.is_empty() {
        return "Update schema model".into();
    }
    let subject = if lines.len() == 1 { lines[0].clone() } else { format!("Update schema model ({} changes)", lines.len()) };
    let extra = lines.len().saturating_sub(MAX);
    lines.truncate(MAX);
    if extra > 0 {
        lines.push(format!("… and {extra} more"));
    }
    if lines.len() == 1 && extra == 0 {
        return subject;
    }
    format!("{subject}\n\n{}", lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"))
}
