//! `open-schema migrate` on real temporary Git repositories (no Docker, no database).

use open_schema_cli::run_with;
use std::fs;
use std::path::Path;
use std::process::Command;

struct P {
    dir: tempfile::TempDir,
}

fn git(d: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(d).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl P {
    fn new(sql: &str) -> P {
        let dir = tempfile::tempdir().unwrap();
        let p = P { dir };
        git(p.path(), &["init", "-q"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
            git(p.path(), &["config", k, v]);
        }
        fs::write(p.path().join("open-schema.yaml"), "name: t\n").unwrap();
        p.sql(sql);
        p.commit();
        p
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn sql(&self, sql: &str) {
        fs::create_dir_all(self.path().join("schema/public")).unwrap();
        fs::write(self.path().join("schema/public/a.sql"), sql).unwrap();
    }

    fn commit(&self) -> String {
        git(self.path(), &["add", "-A"]);
        git(self.path(), &["commit", "-q", "-m", "c"]);
        git(self.path(), &["rev-parse", "HEAD"])
    }

    fn cfg(&self, yaml: &str) {
        fs::write(self.path().join("open-schema.yaml"), format!("name: t\n{yaml}")).unwrap();
        self.commit();
    }

    fn mig(&self, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = ["--project", self.path().to_str().unwrap(), "migrate"].iter().chain(args).map(|a| a.to_string()).collect();
        let home = self.path().join("no-home");
        let env = move |k: &str| (k == "HOME" || k == "XDG_CONFIG_HOME").then(|| home.to_string_lossy().to_string());
        let (mut out, mut err) = (vec![], vec![]);
        let code = run_with(&args, self.path(), &env, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    fn files(&self, dir: &str) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.path().join(dir)).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path().join(rel)).unwrap()
    }
}

const T1: &str = "CREATE TABLE public.t (id int, a text);\n";
const T2: &str = "CREATE TABLE public.t (id int, a text, b int);\n";

fn base() -> P {
    let p = P::new(&format!("{T1}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    let (c, o, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 0, "{o}{e}");
    p
}

fn v_files(p: &P) -> Vec<String> {
    p.files("migrations").into_iter().filter(|n| n.starts_with('V')).collect()
}

#[test]
fn baseline_writes_v_and_repeatables_with_head_in_header() {
    let p = P::new(&format!("{T1}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    let head = git(p.path(), &["rev-parse", "HEAD"]);
    let (c, o, _) = p.mig(&["--baseline", "--json"]);
    assert_eq!(c, 0);
    let j: serde_json::Value = serde_json::from_str(&o).unwrap();
    assert_eq!(j["to"], head);
    assert_eq!(j["written"].as_array().unwrap().len(), 2);
    let f = p.files("migrations");
    assert!(f[0].starts_with("R__") && f[1].starts_with('V') && f[1].ends_with("__baseline.sql"), "{f:?}");
    let v = p.read(&format!("migrations/{}", f[1]));
    assert!(v.starts_with(&format!("-- open-schema: from {head}\n")) && v.contains("CREATE TABLE public.t"));
    assert!(!v.contains(p.path().to_str().unwrap()));
}

#[test]
fn baseline_refused_with_migrations_and_forced_with_newer_timestamp() {
    let p = base();
    let before = v_files(&p);
    let old = p.read(&format!("migrations/{}", before[0]));
    let (c, _, e) = p.mig(&["--baseline"]);
    assert!(c == 1 && e.contains("--force"), "{e}");
    let (c, o, _) = p.mig(&["--baseline", "--force"]);
    assert_eq!(c, 0);
    let after = v_files(&p);
    assert_eq!(after.len(), 2, "{o}");
    assert!(after[1] > after[0]);
    assert_eq!(p.read(&format!("migrations/{}", before[0])), old);
    assert!(!o.contains("R__"), "unchanged repeatables are not rewritten: {o}");
}

#[test]
fn incremental_from_header_after_commit_and_no_change() {
    let p = base();
    let (c, o, _) = p.mig(&[]);
    assert!(c == 0 && o.contains("No changes."), "{o}");
    p.sql(&format!("{T2}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    let (c, _, e) = p.mig(&[]);
    assert!(c == 1 && e.contains("Commit the Project's changes"), "{e}");
    assert_eq!(v_files(&p).len(), 1);
    let head = p.commit();
    let (c, o, e) = p.mig(&["--desc", "Add B!"]);
    assert_eq!(c, 0, "{o}{e}");
    let v = v_files(&p);
    assert_eq!(v.len(), 2);
    assert!(v[1].ends_with("__add_b.sql"), "{v:?}");
    let text = p.read(&format!("migrations/{}", v[1]));
    assert!(text.contains("ADD COLUMN b") && text.starts_with(&format!("-- open-schema: from {head}\n")), "{text}");
    p.commit();
    assert!(p.mig(&[]).1.contains("No changes."));
    let j: serde_json::Value = serde_json::from_str(&p.mig(&["--json"]).1).unwrap();
    assert!(j["written"].as_array().is_some_and(|w| w.is_empty()) && j["from"].is_string(), "{j}");
}

#[test]
fn from_ref_and_unknown_ref() {
    let p = P::new(T1);
    let first = git(p.path(), &["rev-parse", "HEAD"]);
    p.sql(T2);
    p.commit();
    let (c, o, e) = p.mig(&["--from", &first, "--json"]);
    assert_eq!(c, 0, "{o}{e}");
    let j: serde_json::Value = serde_json::from_str(&o).unwrap();
    assert_eq!(j["from"], first);
    assert!(p.read(&format!("migrations/{}", v_files(&p)[0])).contains("ADD COLUMN b"));
    for r in ["nonesiste", "--x"] {
        let (c, _, e) = p.mig(&["--from", r]);
        assert!(c == 2 && !e.is_empty(), "{r}: {e}");
    }
    assert_eq!(v_files(&p).len(), 1);
}

#[test]
fn no_start_point_is_exit_2_and_env_errors_need_no_docker() {
    let p = P::new(T1);
    let (c, _, e) = p.mig(&[]);
    assert!(c == 2 && e.contains("--baseline"), "{e}");
    let (c, _, _) = p.mig(&["--from-env", "nope"]);
    assert!(c == 2 || c == 3, "{c}");
    assert!(p.files("migrations").is_empty());
}

#[test]
fn destructive_needs_flag() {
    let p = base();
    p.sql("CREATE TABLE public.u (id int);\nCREATE VIEW public.v AS SELECT id FROM public.u;\n");
    p.commit();
    let (c, _, e) = p.mig(&[]);
    assert!(c == 1 && e.contains("DROP"), "{e}");
    assert_eq!(p.files("migrations").len(), 2, "nothing written");
    let (c, _, e) = p.mig(&["--allow-destructive"]);
    assert_eq!(c, 0, "{e}");
    let v = v_files(&p);
    assert!(p.read(&format!("migrations/{}", v[1])).contains("-- DESTRUCTIVE:"));
}

#[test]
fn concurrent_index_goes_to_conf_file_and_stale_repeatable_is_deleted() {
    let p = base();
    p.sql(&format!("{T1}CREATE INDEX t_a ON public.t (a);\n"));
    p.commit();
    let (c, o, e) = p.mig(&["--allow-destructive"]);
    assert_eq!(c, 0, "{e}");
    assert!(o.contains("deleted migrations/R__"), "{o}");
    assert!(!p.files("migrations").iter().any(|n| n.starts_with("R__")));
    let conf = p.files("migrations").into_iter().find(|n| n.ends_with(".conf")).unwrap();
    assert_eq!(p.read(&format!("migrations/{conf}")), "executeInTransaction=false\n");
    assert!(p.read(&format!("migrations/{}", conf.trim_end_matches(".conf"))).contains("CONCURRENTLY"));
}

#[test]
fn configured_dir_and_hostile_dirs() {
    let p = P::new(T1);
    p.cfg("flyway:\n  dir: db/migration\n");
    assert_eq!(p.mig(&["--baseline"]).0, 0);
    assert_eq!(p.files("db/migration").len(), 1);
    assert!(!p.path().join("migrations").exists());
    for d in ["/abs", "../x", "a/../../x", "''", "."] {
        p.cfg(&format!("flyway:\n  dir: {d}\n"));
        let (c, _, e) = p.mig(&["--baseline"]);
        assert!(c == 2 && e.contains("flyway.dir"), "{d}: {c} {e}");
    }
    p.cfg("flyway: 3\n");
    assert_eq!(p.mig(&["--baseline"]).0, 2);
}

#[cfg(unix)]
#[test]
fn symlinked_dir_or_parent_rejected() {
    let p = P::new(T1);
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), p.path().join("link")).unwrap();
    fs::create_dir(p.path().join("real")).unwrap();
    std::os::unix::fs::symlink("real", p.path().join("sl")).unwrap();
    for d in ["link", "link/sub", "sl"] {
        p.cfg(&format!("flyway:\n  dir: {d}\n"));
        let (c, _, e) = p.mig(&["--baseline"]);
        assert!(c == 2 && e.contains("flyway.dir"), "{d}: {e}");
    }
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    fs::write(p.path().join("file"), "x").unwrap();
    p.cfg("flyway:\n  dir: file\n");
    assert_eq!(p.mig(&["--baseline"]).0, 2);
}

#[test]
fn existing_v_file_is_never_overwritten_and_timestamps_stay_monotonic() {
    let p = P::new(T1);
    fs::create_dir(p.path().join("migrations")).unwrap();
    let future = "V299912312359__old.sql";
    fs::write(p.path().join("migrations").join(future), format!("-- open-schema: from {}\nSELECT 1;\n", git(p.path(), &["rev-parse", "HEAD"]))).unwrap();
    p.sql(T2);
    p.commit();
    let (c, o, e) = p.mig(&[]);
    assert_eq!(c, 0, "{o}{e}");
    let v = v_files(&p);
    assert_eq!(v[1][..13], *"V300001010000");
    assert_eq!(p.read(&format!("migrations/{future}")), format!("-- open-schema: from {}\nSELECT 1;\n", git(p.path(), &["rev-parse", "HEAD~1"])));
    // A file already at the generated name (concurrent run) makes the write fail, the rest stays.
    let (c, _, _) = p.mig(&["--baseline", "--force"]);
    assert_eq!(c, 0);
}

#[test]
fn write_failure_rolls_back() {
    let p = P::new(T1);
    fs::create_dir(p.path().join("migrations")).unwrap();
    // The expected name of the next baseline exists as a directory: create-new fails, nothing else stays.
    let ts = "V299912312359__x.sql";
    fs::write(p.path().join("migrations").join(ts), "-- open-schema: from x\n").unwrap();
    fs::create_dir(p.path().join("migrations/V300001010000__baseline.sql")).unwrap();
    let (c, _, e) = p.mig(&["--baseline", "--force"]);
    assert_eq!(c, 3, "{e}");
    assert_eq!(p.files("migrations"), ["V299912312359__x.sql", "V300001010000__baseline.sql"]);
}

#[test]
fn outside_git_baseline_has_empty_from_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("open-schema.yaml"), "name: t\n").unwrap();
    fs::create_dir_all(dir.path().join("schema/public")).unwrap();
    fs::write(dir.path().join("schema/public/a.sql"), T1).unwrap();
    let args: Vec<String> = ["--project", dir.path().to_str().unwrap(), "migrate", "--baseline"].iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (vec![], vec![]);
    assert_eq!(run_with(&args, dir.path(), &|_| None, &mut out, &mut err), 0);
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("no Git commit"), "{out}");
    let n = fs::read_dir(dir.path().join("migrations")).unwrap().flatten().next().unwrap().path();
    assert!(fs::read_to_string(n).unwrap().starts_with("-- open-schema: from \n"));
}

#[test]
fn bad_args() {
    let p = P::new(T1);
    for a in [&["--from"][..], &["--from-env"], &["--desc"]] {
        assert_eq!(p.mig(a).0, 2);
    }
}

#[test]
fn unusable_inputs_are_errors_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let args: Vec<String> = ["--project", dir.path().to_str().unwrap(), "migrate", "--baseline"].iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (vec![], vec![]);
    assert_eq!(run_with(&args, dir.path(), &|_| None, &mut out, &mut err), 3, "not a Project");

    let p = base();
    let head = git(p.path(), &["rev-parse", "HEAD"]);
    let m = p.path().join("migrations");
    // A name that is not a version is ignored; a header naming a revision that does not exist is exit 2.
    fs::write(m.join("V0x.sql"), "SELECT 1;\n").unwrap();
    fs::write(m.join("V999999990000__bad_header.sql"), "-- open-schema: from 0000000000000000000000000000000000000000\n").unwrap();
    p.commit();
    let (c, _, e) = p.mig(&[]);
    assert_eq!(c, 2, "{e}");
    // An impossible timestamp cannot be followed by another.
    fs::write(m.join("V999999999999__bad_ts.sql"), format!("-- open-schema: from {head}\n")).unwrap();
    p.sql(T2);
    p.commit();
    let (c, _, e) = p.mig(&[]);
    assert!(c == 3 && e.contains("timestamp"), "{c} {e}");
}

#[test]
fn rename_failure_removes_what_was_created() {
    let p = P::new(&format!("{T1}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    fs::create_dir_all(p.path().join("migrations/R__10_public.v.sql")).unwrap();
    let (c, _, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 3, "{e}");
    assert_eq!(p.files("migrations"), ["R__10_public.v.sql"], "the baseline V file was removed again");
}

struct Broken;
impl std::io::Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("closed"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_output_is_a_runtime_error() {
    use open_schema_cli::migrate::{run, MigrateArgs};
    let p = base();
    let args = |baseline, json| MigrateArgs { baseline, force: true, from: None, from_env: None, allow_destructive: false, desc: None, json };
    assert_eq!(run(p.path(), &args(false, false), &|_| None, &mut Broken).unwrap_err().0, 3, "no change");
    p.commit();
    for json in [true, false] {
        assert_eq!(run(p.path(), &args(true, json), &|_| None, &mut Broken).unwrap_err().0, 3, "json {json}");
        p.commit();
    }
}

const OURS: &str = "-- open-schema: from abc\n-- generated by open-schema 0\n\nDROP VIEW x;\n";

fn snapshot(d: &Path) -> Vec<(String, Option<String>)> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Option<String>)>) {
        let mut es: Vec<_> = fs::read_dir(d).unwrap().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let rel = e.path().strip_prefix(base).unwrap().to_string_lossy().to_string();
            if e.file_type().unwrap().is_dir() {
                out.push((rel, None));
                walk(base, &e.path(), out);
            } else {
                out.push((rel, Some(fs::read_to_string(e.path()).unwrap())));
            }
        }
    }
    let mut v = vec![];
    walk(d, d, &mut v);
    v
}

#[test]
fn only_our_repeatables_are_deleted() {
    let p = base();
    let m = p.path().join("migrations");
    fs::write(m.join("R__seed_data.sql"), "INSERT INTO t VALUES (1);\n").unwrap();
    fs::write(m.join("R__10_public.fake.sql"), "-- not ours\nSELECT 1;\n").unwrap();
    fs::write(m.join("R__10_public.gone.sql"), OURS).unwrap();
    p.sql(T1);
    p.commit();
    let (c, o, e) = p.mig(&["--allow-destructive"]);
    assert_eq!(c, 0, "{o}{e}");
    let f = p.files("migrations");
    assert!(f.contains(&"R__seed_data.sql".to_string()) && f.contains(&"R__10_public.fake.sql".to_string()), "{f:?}");
    assert!(!f.contains(&"R__10_public.gone.sql".to_string()) && !f.contains(&"R__10_public.v.sql".to_string()), "{f:?}");
}

#[test]
fn failure_midway_restores_the_folder() {
    let p = P::new("CREATE TABLE public.t (id int);\nCREATE VIEW public.a AS SELECT id FROM public.t;\nCREATE VIEW public.b AS SELECT id FROM public.t;\n");
    let m = p.path().join("migrations");
    fs::create_dir_all(m.join("R__10_public.b.sql/keep")).unwrap();
    fs::write(m.join("R__10_public.a.sql"), OURS).unwrap();
    fs::write(m.join("R__10_public.gone.sql"), OURS).unwrap();
    let before = snapshot(&m);
    let (c, _, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 3, "{e}");
    assert_eq!(snapshot(&m), before);
}

#[test]
fn last_migration_is_by_timestamp_not_by_name() {
    let p = base();
    let m = p.path().join("migrations");
    let base_v = v_files(&p)[0].clone();
    fs::write(m.join("V9__manual.sql"), "SELECT 1;\n").unwrap();
    fs::write(m.join("Vabc__x.sql"), "SELECT 1;\n").unwrap();
    let head = git(p.path(), &["rev-parse", "HEAD"]);
    p.sql(&format!("{T2}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    p.commit();
    let (c, o, e) = p.mig(&[]);
    assert_eq!(c, 0, "{o}{e}");
    assert!(o.contains(&format!("Base: {head}")), "{o}");
    assert!(v_files(&p).len() == 4 && v_files(&p).iter().any(|n| n > &base_v && n.contains("schema_changes")));
}

#[test]
fn gitignored_project_files_are_refused() {
    let p = P::new(T1);
    fs::write(p.path().join(".gitignore"), "schema/public/hidden.sql\n").unwrap();
    p.commit();
    fs::write(p.path().join("schema/public/hidden.sql"), "CREATE TABLE public.h (id int);\n").unwrap();
    let (c, _, e) = p.mig(&["--baseline"]);
    assert!(c == 1 && e.contains("hidden.sql"), "{e}");
    assert!(p.files("migrations").is_empty());
}

fn sample(d: &Path, name: &str, text: &str) {
    fs::write(d.join(name), text).unwrap();
}

#[test]
fn ours_needs_every_condition() {
    use open_schema_cli::migrate::ours;
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let good = "-- open-schema: from abc\n-- generated by open-schema 1\nSELECT 1;\n";
    sample(d, "R__10_public.v.sql", good);
    assert!(ours(d, "R__10_public.v.sql"));
    for name in ["R__1x_public.v.sql", "R__x0_public.v.sql", "R__10-public.v.sql", "R__10_publicv.sql", "R__10_public.v.txt", "X__10_public.v.sql", "R__.sql"] {
        sample(d, name, good);
        assert!(!ours(d, name), "{name}");
    }
    for (name, text) in [("R__11_a.b.sql", "-- x\n-- generated by open-schema 1\n"), ("R__12_a.b.sql", "-- open-schema: from abc\n-- other\n"), ("R__13_a.b.sql", "-- open-schema: from abc\n"), ("R__14_a.b.sql", "-- other\n-- other\n")] {
        sample(d, name, text);
        assert!(!ours(d, name), "{name}");
    }
    fs::create_dir(d.join("R__15_a.b.sql")).unwrap();
    assert!(!ours(d, "R__15_a.b.sql"));
    assert!(!ours(d, "R__16_a.b.sql"), "missing file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(d.join("R__10_public.v.sql"), d.join("R__17_a.b.sql")).unwrap();
        assert!(!ours(d, "R__17_a.b.sql"));
    }
}

#[test]
fn write_all_validates_names_before_touching_the_disk() {
    use open_schema_cli::migrate::write_all;
    use open_schema_core::flyway::File;
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("m");
    let f = |name: String| File { name, sql: "x\n".into() };
    for name in ["a/b.sql".to_string(), "a\\b.sql".into(), "a\0b.sql".into(), "x".repeat(201)] {
        let (c, _) = write_all(&d, &[f(name.clone())], &[]).unwrap_err();
        assert_eq!(c, 3, "{name:?}");
        assert!(!d.exists(), "{name:?}: nothing created");
    }
    write_all(&d, &[f("x".repeat(200))], &[]).unwrap();
    assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
}

#[test]
fn incremental_from_ref_sees_changed_views() {
    let p = P::new(&format!("{T1}CREATE VIEW public.v AS SELECT id FROM public.t;\n"));
    let first = git(p.path(), &["rev-parse", "HEAD"]);
    p.sql(&format!("{T1}CREATE VIEW public.v AS SELECT id, a FROM public.t;\n"));
    p.commit();
    let (c, o, e) = p.mig(&["--from", &first]);
    assert_eq!(c, 0, "{o}{e}");
    let f = p.files("migrations");
    assert!(f.iter().any(|n| n.starts_with("R__") && p.read(&format!("migrations/{n}")).contains("SELECT id, a")), "{f:?}");
    assert!(f.iter().any(|n| n.starts_with('V') && p.read(&format!("migrations/{n}")).contains("DROP VIEW IF EXISTS public.v")), "{f:?}");
}

/// Commits `after` over a baseline of `before` and returns the text of the migration written.
fn migration(before: &str, after: &str, args: &[&str]) -> (P, String) {
    let p = P::new(before);
    let (c, o, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 0, "{o}{e}");
    p.sql(after);
    p.commit();
    let (c, o, e) = p.mig(args);
    assert_eq!(c, 0, "{o}{e}");
    let v = v_files(&p);
    let text = p.read(&format!("migrations/{}", v[v.len() - 1]));
    (p, text)
}

#[test]
fn foreign_key_moved_away_from_a_dropped_table_is_dropped_once() {
    let c = |r: &str| format!("CREATE TABLE public.y (id int PRIMARY KEY);\nCREATE TABLE public.c (r int, CONSTRAINT f FOREIGN KEY (r) REFERENCES public.{r} (id));\n");
    let (_, v) = migration(&format!("CREATE TABLE public.x (id int PRIMARY KEY);\n{}", c("x")), &c("y"), &["--allow-destructive"]);
    assert_eq!(v.matches("DROP CONSTRAINT f;").count(), 1, "{v}");
}

#[test]
fn function_with_a_new_return_type_is_dropped_in_v_and_created_in_r() {
    let f = |t: &str| format!("CREATE OR REPLACE FUNCTION public.f(a int) RETURNS {t} LANGUAGE sql AS 'select 1';\n");
    let (p, v) = migration(&f("int"), &f("bigint"), &["--allow-destructive"]);
    assert!(v.contains("DROP FUNCTION IF EXISTS public.f(integer);"), "{v}");
    assert!(v.contains("-- DESTRUCTIVE: The function is dropped and created again"), "{v}");
    assert!(!v.contains("CREATE OR REPLACE"), "{v}");
    let r = p.files("migrations").into_iter().find(|n| n.starts_with("R__")).unwrap();
    assert!(p.read(&format!("migrations/{r}")).contains("RETURNS bigint"));
}

#[test]
fn enum_values_and_sequences_are_altered() {
    let s = |values: &str, options: &str| format!("CREATE TYPE public.mood AS ENUM ({values});\nCREATE SEQUENCE public.s {options};\nCREATE TABLE public.t (m public.mood, n int DEFAULT nextval('public.s'));\n");
    let (_, v) = migration(&s("'a'", ""), &s("'a', 'b'", "INCREMENT BY 2"), &[]);
    assert!(v.contains("ALTER TYPE public.mood ADD VALUE 'b';") && v.contains("ALTER SEQUENCE public.s INCREMENT BY 2;"), "{v}");
    assert!(!v.contains("DROP "), "{v}");
}

#[test]
fn old_default_is_dropped_before_the_type_changes() {
    let t = |c: &str| format!("CREATE TABLE public.t (n {c});\n");
    let (_, v) = migration(&t("text DEFAULT '1'"), &t("int DEFAULT 1"), &["--allow-destructive"]);
    let at = |x: &str| v.find(x).unwrap_or_else(|| panic!("{x}: {v}"));
    assert!(at("DROP DEFAULT") < at("TYPE integer") && at("TYPE integer") < at("SET DEFAULT 1"), "{v}");
}

#[test]
fn what_waits_for_an_enum_value_is_named_and_migrated_after_it() {
    let s = |values: &str, rest: &str| format!("CREATE TYPE public.mood AS ENUM ({values});\nCREATE TABLE public.k (m public.mood);\n{rest}");
    let rest = "CREATE TABLE public.u (id int PRIMARY KEY, m public.mood DEFAULT 'c');\nCREATE VIEW public.v AS SELECT id FROM public.u;\n";
    let p = P::new(&s("'a'", ""));
    let (c, o, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 0, "{o}{e}");
    p.sql(&s("'a', 'c'", rest));
    p.commit();
    let (c, o, e) = p.mig(&[]);
    assert_eq!(c, 1, "{o}{e}");
    assert!(e.contains("table:public.u") && e.contains("view:public.v"), "{o}{e}");
    // The values first, the rest after.
    for sql in [s("'a', 'c'", ""), s("'a', 'c'", rest)] {
        p.sql(&sql);
        p.commit();
        let (c, o, e) = p.mig(&[]);
        assert_eq!(c, 0, "{o}{e}");
    }
    // Nothing uses the enum: one migration that creates it again, which is destructive.
    let t = |values: &str, rest: &str| format!("CREATE TYPE public.mood AS ENUM ({values});\n{rest}");
    let p = P::new(&t("'a'", ""));
    let (c, o, e) = p.mig(&["--baseline"]);
    assert_eq!(c, 0, "{o}{e}");
    p.sql(&t("'a', 'c'", rest));
    p.commit();
    assert_eq!(p.mig(&[]).0, 1);
    let (c, o, e) = p.mig(&["--allow-destructive"]);
    assert_eq!(c, 0, "{o}{e}");
    let v = p.read(&format!("migrations/{}", v_files(&p).last().unwrap()));
    assert!(v.contains("DROP TYPE public.mood;") && v.contains("CREATE TABLE public.u"), "{v}");
}

/// The objects of a file that cannot be read look dropped (now) or new (at the starting commit).
#[test]
fn files_that_cannot_be_read_stop_the_migration() {
    let p = P::new("CREATE TABLE (");
    let broken = git(p.path(), &["rev-parse", "HEAD"]);
    p.sql(T1);
    let good = p.commit();
    let (c, _, e) = p.mig(&["--from", &broken]);
    assert!(c == 2 && e.contains(&broken) && e.contains("schema/public/a.sql"), "{c} {e}");
    p.sql("CREATE TABLE (");
    p.commit();
    for args in [&["--from", &good, "--allow-destructive"][..], &["--baseline"]] {
        let (c, _, e) = p.mig(args);
        assert!(c == 3 && e.contains("schema/public/a.sql"), "{c} {e}");
    }
    assert!(v_files(&p).is_empty());
}
