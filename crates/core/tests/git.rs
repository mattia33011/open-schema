//! The Git wrapper against real repositories: a bare remote and two clones, like two colleagues.
use open_schema_core::git::{self, Conflict, PullOutcome, PushOutcome, Side};
use open_schema_core::project::Project;
use open_schema_core::session::Session;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn sh(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).env("LC_ALL", "C").output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join(rel)).unwrap_or_default()
}

fn identify(dir: &Path, who: &str) {
    sh(dir, &["config", "user.name", who]);
    sh(dir, &["config", "user.email", &format!("{who}@example.com")]);
    sh(dir, &["config", "commit.gpgsign", "false"]);
}

const T: &str = "CREATE TABLE public.t (\n    id bigint NOT NULL,\n    a text\n);\n";

struct World {
    _tmp: tempfile::TempDir,
    remote: PathBuf,
    ann: PathBuf,
    bob: PathBuf,
}

/// A remote with a Project in it, cloned by Ann and Bob.
fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let remote = tmp.path().join("remote.git");
    fs::create_dir(&remote).unwrap();
    sh(&remote, &["init", "--bare", "--quiet"]);
    sh(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let seed = tmp.path().join("seed");
    fs::create_dir(&seed).unwrap();
    sh(&seed, &["init", "--quiet"]);
    sh(&seed, &["checkout", "-q", "-b", "main"]);
    identify(&seed, "seed");
    write(&seed, "open-schema.yaml", "name: shop\n");
    write(&seed, "schema/public/t.sql", T);
    sh(&seed, &["add", "."]);
    sh(&seed, &["commit", "-qm", "seed"]);
    sh(&seed, &["remote", "add", "origin", remote.to_str().unwrap()]);
    sh(&seed, &["push", "-q", "-u", "origin", "main"]);
    let clone = |name: &str| {
        let d = tmp.path().join(name);
        git::clone(remote.to_str().unwrap(), &d).unwrap();
        identify(&d, name);
        d
    };
    let (ann, bob) = (clone("ann"), clone("bob"));
    World { _tmp: tmp, remote, ann, bob }
}

fn edit(dir: &Path, text: &str) {
    write(dir, "schema/public/t.sql", text);
}

#[test]
fn info_reports_what_is_missing() {
    let d = tempfile::tempdir().unwrap();
    let i = git::info(d.path());
    assert!(i.installed && !i.repo && !i.configured);
    assert!(i.remotes.is_empty() && i.branch.is_none() && i.upstream.is_none());
    sh(d.path(), &["init", "--quiet"]);
    let i = git::info(d.path());
    assert!(i.repo && i.remotes.is_empty() && i.changed.is_empty());
    write(d.path(), "x", "1");
    assert!(git::info(d.path()).changed.is_empty(), "files outside the Project do not count");
    write(d.path(), "schema/x.sql", "1");
    assert_eq!(git::info(d.path()).changed, ["schema/"], "untracked Project files do");
}

#[test]
fn clone_edit_commit_push_and_the_colleague_pulls() {
    let w = world();
    let i = git::info(&w.ann);
    assert!(i.configured && i.branch.as_deref() == Some("main") && i.upstream.as_deref() == Some("origin/main"));
    assert!(i.changed.is_empty() && !i.merging && !i.stash && i.remotes == ["origin"]);

    edit(&w.ann, &T.replace("a text", "a text,\n    b int"));
    assert_eq!(git::info(&w.ann).changed, ["schema/public/t.sql"]);
    // Something else the user staged must stay out of the commit.
    write(&w.ann, "notes.txt", "mine");
    sh(&w.ann, &["add", "notes.txt"]);
    git::commit(&w.ann, "Add column b", &[]).unwrap();
    assert_eq!(sh(&w.ann, &["show", "--name-only", "--format=%s", "HEAD"]), "Add column b\n\nschema/public/t.sql");
    assert_eq!(git::push(&w.ann).unwrap(), PushOutcome::Pushed);

    git::fetch(&w.bob).unwrap();
    assert_eq!(git::info(&w.bob).behind, 1);
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::Merged);
    assert!(read(&w.bob, "schema/public/t.sql").contains("b int"));
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::UpToDate);
}

#[test]
fn a_rejected_push_is_pull_then_push_again() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a text,\n    b int"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    write(&w.bob, "schema/public/u.sql", "CREATE TABLE public.u (id bigint);\n");
    git::commit(&w.bob, "bob", &[]).unwrap();
    assert_eq!(git::push(&w.bob).unwrap(), PushOutcome::Rejected);
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::Merged);
    assert_eq!(git::push(&w.bob).unwrap(), PushOutcome::Pushed);
    assert!(read(&w.bob, "schema/public/t.sql").contains("b int") && w.remote.join("HEAD").exists());
    assert_eq!(sh(&w.remote, &["log", "--format=%s", "-n", "1", "--no-merges"]), "bob");
}

#[test]
fn a_dirty_pull_stops_unless_it_may_set_changes_aside() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a text,\n    b int"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();

    write(&w.bob, "schema/public/u.sql", "CREATE TABLE public.u (id bigint);\n");
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::Dirty);
    assert!(!read(&w.bob, "schema/public/t.sql").contains("b int"), "nothing was done");
    assert_eq!(git::pull(&w.bob, true).unwrap(), PullOutcome::Merged);
    assert!(read(&w.bob, "schema/public/t.sql").contains("b int"));
    assert!(read(&w.bob, "schema/public/u.sql").contains("public.u"), "the local file is back");
    assert!(!git::info(&w.bob).stash, "applied cleanly: the stash is gone");
}

#[test]
fn conflicts_are_resolved_per_file_and_the_merge_concluded() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob", &[]).unwrap();

    let PullOutcome::Conflicts { files } = git::pull(&w.bob, false).unwrap() else { panic!("expected conflicts") };
    assert_eq!(files, [Conflict { path: "schema/public/t.sql".into(), code: "UU".into() }]);
    assert!(git::info(&w.bob).merging);
    assert!(git::finish_merge(&w.bob).is_err(), "not while a file conflicts");
    assert!(git::pull(&w.bob, false).is_err(), "no second pull on top");
    assert!(git::commit(&w.bob, "x", &[]).is_err());
    assert!(git::resolve(&w.bob, "schema/public/other.sql", Side::Mine).is_err());
    git::resolve(&w.bob, "schema/public/t.sql", Side::Theirs).unwrap();
    assert!(read(&w.bob, "schema/public/t.sql").contains("varchar(5)"));
    git::finish_merge(&w.bob).unwrap();
    assert!(!git::info(&w.bob).merging);
    assert_eq!(git::push(&w.bob).unwrap(), PushOutcome::Pushed);
}

#[test]
fn mine_keeps_the_local_side_and_a_merge_can_be_aborted() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob", &[]).unwrap();
    git::pull(&w.bob, false).unwrap();
    git::abort_merge(&w.bob).unwrap();
    assert!(read(&w.bob, "schema/public/t.sql").contains("varchar(9)") && !git::info(&w.bob).merging);
    assert!(git::abort_merge(&w.bob).is_err());
    git::pull(&w.bob, false).unwrap();
    git::resolve(&w.bob, "schema/public/t.sql", Side::Mine).unwrap();
    assert!(read(&w.bob, "schema/public/t.sql").contains("varchar(9)"));
    git::finish_merge(&w.bob).unwrap();
}

#[test]
fn deleted_by_one_side_is_resolved_by_removing_or_keeping() {
    let w = world();
    sh(&w.ann, &["rm", "-q", "schema/public/t.sql"]);
    git::commit(&w.ann, "ann drops t", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob edits t", &[]).unwrap();
    let PullOutcome::Conflicts { files } = git::pull(&w.bob, false).unwrap() else { panic!() };
    assert_eq!(files[0].code, "UD");
    git::resolve(&w.bob, "schema/public/t.sql", Side::Theirs).unwrap();
    assert!(!w.bob.join("schema/public/t.sql").exists());
    git::finish_merge(&w.bob).unwrap();
}

#[test]
fn a_stash_with_conflicts_stays_until_resolved() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    let PullOutcome::Conflicts { files } = git::pull(&w.bob, true).unwrap() else { panic!() };
    assert_eq!(files.len(), 1);
    let i = git::info(&w.bob);
    assert!(i.stash && !i.merging, "the pull merged; applying the stash conflicts and keeps it");
    // "Mine" is the stash here (the user's own edit).
    git::resolve(&w.bob, "schema/public/t.sql", Side::Mine).unwrap();
    assert!(read(&w.bob, "schema/public/t.sql").contains("varchar(9)"));
    assert!(!git::info(&w.bob).stash, "the last conflict resolved drops the stash");
}

#[test]
fn a_stash_waits_while_the_merge_conflicts_and_applies_after() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob", &[]).unwrap();
    write(&w.bob, "schema/public/u.sql", "CREATE TABLE public.u (id bigint);\n");
    assert!(matches!(git::pull(&w.bob, true).unwrap(), PullOutcome::Conflicts { .. }));
    assert!(git::info(&w.bob).stash, "kept: the merge did not finish");
    git::resolve(&w.bob, "schema/public/t.sql", Side::Mine).unwrap();
    git::finish_merge(&w.bob).unwrap();
    assert_eq!(git::stash_apply(&w.bob).unwrap(), PullOutcome::Merged);
    assert!(read(&w.bob, "schema/public/u.sql").contains("public.u") && !git::info(&w.bob).stash);
    assert!(git::stash_apply(&w.bob).is_err());
}

#[test]
fn the_commit_carries_the_ai_trailer_only_with_agents() {
    assert_eq!(git::trailer(&[]), None);
    assert_eq!(git::trailer(&["  ".into()]), None);
    assert_eq!(git::trailer(&["claude-code".into(), "co\ndex".into()]).as_deref(), Some("AI-Assisted: claude-code, codex"));
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "  msg  ", &["claude-code".into()]).unwrap();
    assert_eq!(sh(&w.ann, &["log", "-n", "1", "--format=%B"]), "msg\n\nAI-Assisted: claude-code");
    assert!(git::commit(&w.ann, "  ", &[]).is_err());
    assert!(git::commit(&w.ann, "nothing", &[]).is_err(), "nothing to commit is an error");
}

#[test]
fn a_hostile_message_is_one_argument() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    let m = "--amend $(touch pwned); `touch pwned2` \"quote\"";
    git::commit(&w.ann, m, &[]).unwrap();
    assert_eq!(sh(&w.ann, &["log", "-n", "1", "--format=%s"]), m);
    assert!(!w.ann.join("pwned").exists() && !w.ann.join("pwned2").exists());
}

#[test]
fn push_without_upstream_publishes_to_the_only_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let remote = tmp.path().join("r.git");
    fs::create_dir(&remote).unwrap();
    sh(&remote, &["init", "--bare", "--quiet"]);
    let dir = tmp.path().join("p");
    fs::create_dir(&dir).unwrap();
    assert!(git::push(&dir).is_err());
    git::init(&dir, Some(remote.to_str().unwrap())).unwrap();
    identify(&dir, "p");
    assert!(git::info(&dir).repo && git::info(&dir).remotes == ["origin"]);
    assert!(git::init(&dir, Some("elsewhere")).is_err(), "origin exists");
    git::init(&dir, None).unwrap();
    write(&dir, "open-schema.yaml", "name: p\n");
    write(&dir, "schema/public/t.sql", T);
    git::commit(&dir, "first", &[]).unwrap();
    assert_eq!(git::push(&dir).unwrap(), PushOutcome::Pushed);
    assert!(git::info(&dir).upstream.is_some());
    sh(&dir, &["remote", "add", "second", remote.to_str().unwrap()]);
    sh(&dir, &["checkout", "-q", "-b", "side"]);
    let e = git::push(&dir).unwrap_err();
    assert!(e.contains("More than one remote"), "{e}");
}

#[test]
fn urls_and_refs_cannot_be_options() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(git::clone("--upload-pack=touch x", &tmp.path().join("c")).is_err());
    assert!(git::clone("ext::sh -c touch% x", &tmp.path().join("d")).is_err(), "ext transport is refused");
    assert!(!Path::new("x").exists() && !tmp.path().join("x").exists());
    let w = world();
    assert!(git::init(&w.ann, Some("-x")).is_err());
    let cur = Session::new(Project::open(&w.ann).unwrap()).state();
    assert!(git::diff(&w.ann, &cur, "--output=x").is_err());
    assert!(git::diff(&w.ann, &cur, "nope").is_err());
}

#[test]
fn diff_and_draft_come_from_the_model_not_the_text() {
    let w = world();
    let state = |d: &Path| Session::new(Project::open(d).unwrap()).state();
    assert!(git::diff(&w.ann, &state(&w.ann), "HEAD").unwrap().is_empty());
    assert_eq!(git::draft(&w.ann, &state(&w.ann)).unwrap().message, "Update schema model");
    // Reformatting only is no change.
    edit(&w.ann, "create table public.t(id bigint not null, a text);");
    assert!(git::diff(&w.ann, &state(&w.ann), "HEAD").unwrap().is_empty());
    edit(&w.ann, &T.replace("a text", "a text,\n    b int"));
    write(&w.ann, "schema/public/u.sql", "CREATE TABLE public.u (id bigint);\n");
    let items = git::diff(&w.ann, &state(&w.ann), "HEAD").unwrap();
    assert!(items.iter().all(|i| i.mark.is_none()) && items.len() >= 2, "{items:?}");
    let d = git::draft(&w.ann, &state(&w.ann)).unwrap();
    assert!(d.message.starts_with("Update schema model (") && d.message.contains("- add table public.u") && d.message.contains("- add column public.t.b"), "{}", d.message);
    assert!(d.assisted_by.is_empty());
    // Against a branch and a commit; the refs list offers both.
    let refs = git::refs(&w.ann).unwrap();
    assert!(refs.iter().any(|r| r.kind == "branch" && r.name == "main") && refs.iter().any(|r| r.kind == "remote" && r.name == "origin/main") && refs.iter().any(|r| r.kind == "commit"));
    git::commit(&w.ann, "two", &[]).unwrap();
    let old = refs.iter().find(|r| r.kind == "commit").unwrap().name.clone();
    let back = git::diff(&w.ann, &state(&w.ann), &old).unwrap();
    assert!(back.len() >= 2);
    assert!(git::diff(&w.ann, &state(&w.ann), "origin/main").unwrap().len() >= 2);
}

#[test]
fn a_project_in_a_subfolder_works_from_there() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    sh(repo, &["init", "--quiet"]);
    identify(repo, "sub");
    let root = repo.join("db");
    write(&root, "open-schema.yaml", "name: s\n");
    write(&root, "schema/public/t.sql", T);
    write(repo, "README.md", "x");
    git::commit(&root, "first", &[]).unwrap();
    assert!(sh(repo, &["show", "--name-only", "--format=", "HEAD"]).contains("db/schema/public/t.sql"));
    assert!(!sh(repo, &["show", "--name-only", "--format=", "HEAD"]).contains("README"));
    write(&root, "schema/public/t.sql", &T.replace("a text", "a int"));
    let state = Session::new(Project::open(&root).unwrap()).state();
    assert!(!git::diff(&root, &state, "HEAD").unwrap().is_empty());
    let committed = git::state_at(&root, Some("HEAD")).unwrap();
    assert!(committed.tables.values().next().unwrap().columns[1].data_type == "text");
    assert_eq!(git::schema_at(&root, "HEAD").unwrap().tables, committed.tables);
}

#[test]
fn status_records_of_every_kind_parse() {
    let raw = b"# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -3\0\
1 .M N... 100644 100644 100644 a b schema/a b.sql\0\
2 R. N... 100644 100644 100644 a b R100 new.sql\0old.sql\0\
u UU N... 1 2 3 4 a b c schema/c.sql\0? new file\0! ignored\0";
    let s = git::parse_status(raw).unwrap();
    assert_eq!((s.branch.as_deref(), s.upstream.as_deref(), s.ahead, s.behind), (Some("main"), Some("origin/main"), 2, 3));
    let paths: Vec<_> = s.entries.iter().map(|e| (e.path.as_str(), e.x, e.y, e.unmerged)).collect();
    assert_eq!(paths, [("schema/a b.sql", '.', 'M', false), ("new.sql", 'R', '.', false), ("schema/c.sql", 'U', 'U', true), ("new file", '?', '?', false)]);
    assert_eq!(git::parse_status(b"# branch.head (detached)\0").unwrap().branch, None);
    assert_eq!(git::parse_status(b"").unwrap(), Default::default());
    for bad in [&b"x what"[..], b"1 .M", b"1 M N... 1 1 1 a b p", b"# branch.ab 1 2", b"# branch.ab +x -1", b"# branch.ab +1 y", b"# branch.ab +1", b"?x", b"? ", b"1 .M N... 1 1 1 a b "] {
        assert!(git::parse_status(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
    }
}

#[test]
fn the_configured_merge_tool_resolves_a_file() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob", &[]).unwrap();
    assert!(git::resolve_with_tool(&w.bob, "schema/public/t.sql").is_err(), "no conflict yet");
    git::pull(&w.bob, false).unwrap();
    // A tool that keeps the other side, so the result is easy to tell.
    sh(&w.bob, &["config", "merge.tool", "keep"]);
    sh(&w.bob, &["config", "mergetool.keep.cmd", "cp \"$REMOTE\" \"$MERGED\""]);
    sh(&w.bob, &["config", "mergetool.keep.trustExitCode", "true"]);
    git::resolve_with_tool(&w.bob, "schema/public/t.sql").unwrap();
    assert!(git::info(&w.bob).conflicts.is_empty() && read(&w.bob, "schema/public/t.sql").contains("varchar(5)"));
    assert!(!w.bob.join("schema/public/t.sql.orig").exists(), "no backup left behind");
    git::finish_merge(&w.bob).unwrap();
    assert!(git::finish_merge(&w.bob).is_err(), "nothing to finish now");
}

#[test]
fn errors_say_what_is_wrong() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    fs::create_dir(&dir).unwrap();
    git::init(&dir, None).unwrap();
    identify(&dir, "p");
    assert!(git::pull(&dir, false).unwrap_err().contains("remote branch"));
    write(&dir, "open-schema.yaml", "name: p\n");
    git::commit(&dir, "first", &[]).unwrap();
    assert!(git::push(&dir).unwrap_err().contains("No remote"));
    sh(&dir, &["remote", "add", "origin", tmp.path().join("missing.git").to_str().unwrap()]);
    assert!(git::push(&dir).unwrap_err().starts_with("git push"), "not a rejection");
    assert!(git::state_at(&dir, None).unwrap().tables.is_empty());
    // A commit without a Project in it compares as empty.
    write(&dir, "other.txt", "x");
    sh(&dir, &["add", "other.txt"]);
    sh(&dir, &["mv", "open-schema.yaml", "moved.yaml"]);
    sh(&dir, &["commit", "-qm", "no project"]);
    assert!(git::state_at(&dir, Some("HEAD")).unwrap().tables.is_empty());
    assert!(git::stash_apply(&dir).is_err());
    assert!(git::resolve(&dir, "x", Side::Mine).is_err());
}

#[test]
fn a_merge_that_fails_without_conflicts_is_an_error() {
    let w = world();
    write(&w.ann, "schema/public/u.sql", "CREATE TABLE public.u (id bigint);\n");
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    // A stale lock makes Git refuse the merge (a failure that is not a conflict).
    write(&w.bob, ".git/index.lock", "");
    let e = git::pull(&w.bob, false).unwrap_err();
    assert!(e.starts_with("git merge") && e.contains("index.lock"), "{e}");
    fs::remove_file(w.bob.join(".git/index.lock")).unwrap();
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::Merged);
}

#[test]
fn the_message_names_every_kind_of_change() {
    use open_schema_core::model::QName;
    use open_schema_core::review::{Change, ReviewItem, Target};
    let q = QName::new("public", "t");
    let it = |target, change| ReviewItem { target, change, mark: None, before: None, after: None };
    assert_eq!(git::message_for(&[]), "Update schema model");
    assert_eq!(git::message_for(&[it(Target::Table { table: q.clone() }, Change::Added)]), "add table public.t");
    let m = git::message_for(&[
        it(Target::Column { table: q.clone(), name: "c".into() }, Change::Modified),
        it(Target::Constraint { table: q.clone(), name: "k".into() }, Change::Removed),
        it(Target::ForeignKey { table: q.clone(), name: "f".into() }, Change::Added),
        it(Target::Index { table: q.clone(), name: "i".into() }, Change::Added),
        it(Target::Object { object: "view".into(), name: q.clone() }, Change::Added),
        it(Target::Entity { path: "diagrams/m.yaml".into(), table: "public.t".into() }, Change::Added),
        it(Target::Area { path: "diagrams/m.yaml".into(), name: "a".into() }, Change::Added),
        it(Target::Note { path: "diagrams/m.yaml".into(), text: "n".into(), x: 0, y: 0 }, Change::Added),
        it(Target::Diagram { path: "diagrams/n.yaml".into() }, Change::Added),
    ]);
    assert_eq!(
        m,
        "Update schema model (7 changes)\n\n- change column public.t.c\n- drop constraint public.t.k\n- add foreign key public.t.f\n- add index public.t.i\n- add view public.t\n- update diagram diagrams/m.yaml\n- update diagram diagrams/n.yaml"
    );
    let many: Vec<_> = (0..35).map(|i| it(Target::Table { table: QName::new("public", format!("t{i}")) }, Change::Added)).collect();
    let m = git::message_for(&many);
    assert!(m.starts_with("Update schema model (35 changes)") && m.ends_with("- … and 5 more") && m.lines().count() == 2 + 31, "{m}");
}

#[test]
fn only_the_projects_files_count_for_changes_and_for_the_stash() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    write(&w.bob, "notes.txt", "unrelated");
    write(&w.bob, "other/dir/file.txt", "unrelated too");
    assert!(git::info(&w.bob).changed.is_empty(), "files outside the Project are not changes");
    assert_eq!(git::pull(&w.bob, false).unwrap(), PullOutcome::Merged, "and never make a pull dirty");
    // A local Project change in a new folder is set aside; the unrelated files stay where they are.
    write(&w.bob, "schema/new/n.sql", "CREATE TABLE new.n (id bigint);\n");
    assert_eq!(git::info(&w.bob).changed.len(), 1);
    edit(&w.ann, &T.replace("a text", "a varchar(7)"));
    git::commit(&w.ann, "ann2", &[]).unwrap();
    git::push(&w.ann).unwrap();
    assert_eq!(git::pull(&w.bob, true).unwrap(), PullOutcome::Merged);
    assert_eq!(read(&w.bob, "notes.txt"), "unrelated");
    assert!(read(&w.bob, "schema/new/n.sql").contains("new.n") && read(&w.bob, "schema/public/t.sql").contains("varchar(7)"));
}

#[test]
fn the_merge_tool_is_for_edits_on_both_sides_only() {
    let w = world();
    sh(&w.ann, &["rm", "-q", "schema/public/t.sql"]);
    git::commit(&w.ann, "ann drops t", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    git::commit(&w.bob, "bob edits t", &[]).unwrap();
    git::pull(&w.bob, false).unwrap();
    let e = git::resolve_with_tool(&w.bob, "schema/public/t.sql").unwrap_err();
    assert!(e.contains("Mine or Theirs"), "{e}");
    assert_eq!(sh(&w.bob, &["status", "--porcelain"]).lines().filter(|l| l.starts_with("??")).count(), 0, "no leftovers");
}

#[test]
fn a_repository_config_cannot_run_a_command_on_status() {
    let w = world();
    let pwned = w.ann.join("pwned");
    sh(&w.ann, &["config", "core.fsmonitor", &format!("touch {}; true", pwned.display())]);
    git::info(&w.ann);
    assert!(!pwned.exists());
}

#[cfg(target_os = "linux")] // macOS and Windows do not let such a file exist
#[test]
fn a_non_utf8_path_is_refused_with_a_clear_message() {
    use std::os::unix::ffi::OsStrExt;
    let w = world();
    fs::write(w.ann.join("schema").join(std::ffi::OsStr::from_bytes(b"bad\xff.sql")), "x").unwrap();
    let e = git::commit(&w.ann, "x", &[]).unwrap_err();
    assert!(e.contains("UTF-8"), "{e}");
}

#[test]
fn a_foreign_conflict_does_not_drop_a_waiting_stash() {
    let w = world();
    // A stash named like ours waits (an earlier pull), then an unrelated cherry-pick conflicts.
    edit(&w.bob, &T.replace("a text", "a varchar(1)"));
    sh(&w.bob, &["stash", "push", "-m", "open-schema: before pull"]);
    sh(&w.bob, &["checkout", "-q", "-b", "side"]);
    edit(&w.bob, &T.replace("a text", "a varchar(2)"));
    git::commit(&w.bob, "side", &[]).unwrap();
    sh(&w.bob, &["checkout", "-q", "main"]);
    edit(&w.bob, &T.replace("a text", "a varchar(3)"));
    git::commit(&w.bob, "main", &[]).unwrap();
    assert!(!Command::new("git").arg("-C").arg(&w.bob).args(["cherry-pick", "side"]).output().unwrap().status.success());
    git::resolve(&w.bob, "schema/public/t.sql", Side::Mine).unwrap();
    assert!(git::info(&w.bob).stash, "still waiting: it was not what conflicted");
}

#[test]
fn hostile_arguments_are_refused_one_by_one() {
    let tmp = tempfile::tempdir().unwrap();
    for bad in ["", "-x", "a\nb", "a\u{7}b"] {
        assert!(git::clone(bad, &tmp.path().join("c")).unwrap_err().contains("nvalid"), "{bad:?}");
    }
    assert!(git::clone("x", Path::new("/")).is_err(), "no folder name");
}

#[test]
fn no_pull_while_an_applied_stash_still_conflicts() {
    let w = world();
    edit(&w.ann, &T.replace("a text", "a varchar(5)"));
    git::commit(&w.ann, "ann", &[]).unwrap();
    git::push(&w.ann).unwrap();
    edit(&w.bob, &T.replace("a text", "a varchar(9)"));
    assert!(matches!(git::pull(&w.bob, true).unwrap(), PullOutcome::Conflicts { .. }));
    let e = git::pull(&w.bob, false).unwrap_err();
    assert!(e.contains("merge is"), "{e}");
}

#[test]
fn probe_tells_a_project_from_other_repositories_without_cloning() {
    let w = world();
    let url = w.remote.to_str().unwrap();
    let scan = git::probe(url).unwrap();
    assert!(scan.project && scan.projects.is_empty() && scan.dbs == 0, "{scan:?}");

    // A repository with models and a nested Project, but no Project at the top.
    let other = w._tmp.path().join("other");
    fs::create_dir_all(&other).unwrap();
    sh(&other, &["init", "--quiet", "-b", "main"]);
    identify(&other, "ann");
    write(&other, "a.dbs", "x");
    write(&other, "sub/b.dbs", "x");
    write(&other, "apps/shop/open-schema.yaml", "name: shop\n");
    sh(&other, &["add", "."]);
    sh(&other, &["commit", "--quiet", "-m", "m"]);
    let scan = git::probe(other.to_str().unwrap()).unwrap();
    assert!(!scan.project && scan.dbs == 2 && scan.projects == ["apps/shop"], "{scan:?}");

    // An empty repository holds nothing; a wrong URL is an error; an option is refused.
    let empty = w._tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    sh(&empty, &["init", "--quiet", "-b", "main"]);
    assert_eq!(git::probe(empty.to_str().unwrap()).unwrap(), git::RemoteScan::default());
    assert!(git::probe(w._tmp.path().join("nope").to_str().unwrap()).is_err());
    assert!(git::probe("--upload-pack=x").is_err());
}
