//! The generated migrations applied by the real Flyway image (Docker) to a throwaway Postgres 18:
//! fresh, upgrade, `--from-env`. Set OPEN_SCHEMA_SKIP_DOCKER=1 to skip.

#[path = "../../pg/tests/common/mod.rs"]
mod common;

use common::{copy_dir, docker::docker, Pg, Setup};
use open_schema_core::compare::{compare, CompareOptions};
use open_schema_core::ddl::full_script;
use open_schema_core::model::Schema;
use open_schema_core::project::Project;
use open_schema_pg::connect::connect;
use open_schema_pg::introspect::introspect;
use open_schema_db::secret::{Keyring, Secrets};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

const IMAGE: &str = "flyway/flyway:11.20.3";

fn git(d: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(d).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit(d: &Path) {
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "c"]);
}

/// The shop fixture plus two scratch tables, in a fresh Git repository.
fn prepare(root: &Path) {
    fs::write(root.join("schema/public/scratch.sql"), "CREATE TABLE public.scratch (id int PRIMARY KEY, note text);\n").unwrap();
    fs::write(root.join("schema/public/scratch2.sql"), "CREATE TABLE public.scratch2 (id int PRIMARY KEY);\n").unwrap();
    git(root, &["init", "-q"]);
    for (k, v) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(root, &["config", k, v]);
    }
    commit(root);
}

/// The first file under `schema/` containing `locator`.
fn find(root: &Path, locator: &str) -> std::path::PathBuf {
    fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
        }
    }
    let mut all = vec![];
    walk(&root.join("schema"), &mut all);
    all.sort();
    all.into_iter().find(|p| fs::read_to_string(p).is_ok_and(|t| t.contains(locator))).unwrap_or_else(|| panic!("no file has {locator}"))
}

fn replace(root: &Path, locator: &str, from: &str, to: &str) {
    let p = find(root, locator);
    let t = fs::read_to_string(&p).unwrap();
    assert!(t.contains(from), "{p:?}: {from}");
    fs::write(p, t.replacen(from, to, 1)).unwrap();
}

/// Upgrade A -> B, one commit per step.
fn edit_to_b(root: &Path) {
    replace(root, "CREATE TABLE store.category", "  name text NOT NULL", "  -- @prior name\n  label text NOT NULL");
    commit(root);
    replace(root, "CREATE TABLE public.\"user\"", "  tags ", "  nick text,\n  tags ");
    commit(root);
    replace(root, "CREATE TABLE public.address", "CREATE TABLE public.address", "CREATE INDEX address_city_idx ON public.address (city);\nCREATE TABLE public.address");
    commit(root);
    replace(root, "CREATE VIEW store.v_order_total", "AS total", "AS total, count(*) AS n_items");
    commit(root);
    fs::write(root.join("schema/public/functions/city_upper.sql"), "CREATE FUNCTION public.city_upper() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  NEW.city := upper(NEW.city);\n  RETURN NEW;\nEND $$;\n").unwrap();
    let a = find(root, "CREATE TABLE public.address");
    let t = fs::read_to_string(&a).unwrap();
    fs::write(&a, format!("{t}\nCREATE TRIGGER address_city_upper BEFORE INSERT ON public.address FOR EACH ROW EXECUTE FUNCTION public.city_upper();\n")).unwrap();
    commit(root);
    fs::remove_file(find(root, "CREATE TABLE public.scratch (")).unwrap();
    commit(root);
}

fn cli(root: &Path, home: &Path, args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = ["--project", root.to_str().unwrap()].iter().chain(args).map(|a| a.to_string()).collect();
    let h = home.to_string_lossy().to_string();
    let env = move |k: &str| matches!(k, "HOME" | "XDG_CONFIG_HOME").then(|| h.clone());
    let (mut out, mut err) = (vec![], vec![]);
    let code = open_schema_cli::run_with(&args, root, &env, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

fn migrate(root: &Path, home: &Path, args: &[&str]) -> String {
    let mut a = vec!["migrate"];
    a.extend(args);
    let (c, o, e) = cli(root, home, &a);
    assert_eq!(c, 0, "{o}{e}");
    commit(root); // the next migrate needs a clean Project, migrations included
    o
}

/// Real Flyway (the transactional lock is off: CREATE INDEX CONCURRENTLY would wait for it forever) against `db`, the Project's `migrations/` mounted read-only. (success, output).
fn flyway(pg: &Pg, root: &Path, db: &str, extra: &[&str]) -> (bool, String) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!("os-flyway-test-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let sql = format!("{}:/flyway/sql:ro", root.join("migrations").display());
    let url = format!("-url=jdbc:postgresql://127.0.0.1:{}/{db}", pg.port);
    let mut args = vec!["run", "--rm", "--name", &name, "--network", "host", "-v", &sql, IMAGE, &url, "-user=postgres", "-password=x", "-connectRetries=5", "-postgresql.transactional.lock=false"];
    args.extend(extra);
    args.push("migrate");
    let o = docker(&args, "");
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

fn flyway_ok(pg: &Pg, root: &Path, db: &str, extra: &[&str]) -> String {
    let (ok, out) = flyway(pg, root, db, extra);
    assert!(ok, "{out}");
    let line = out.lines().find(|l| l.contains("Successfully applied") || l.contains("is up to date")).unwrap_or_else(|| panic!("{out}"));
    println!("flyway {db}: {line}");
    out
}

struct NoKeyring;
impl Keyring for NoKeyring {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A database read by the introspection (Flyway's own table aside).
fn read(pg: &Pg, db: &str) -> Schema {
    let mut ds = pg.datasource("t", db);
    ds.exclude = vec!["public.flyway_schema_history".into()];
    let env = |_: &str| None;
    let secrets = Secrets { keyring: &NoKeyring, pgpass: None, env: &env };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let mut c = connect(&ds, &secrets).await.unwrap();
        introspect(&mut c, &ds, true).await.unwrap().0
    })
}

fn diff(pg: &Pg, a: &str, b: &str) -> Vec<String> {
    let ds = pg.datasource("t", a);
    let o = CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    compare(&read(pg, a), &read(pg, b), None, &o).unwrap().changes.iter().map(|c| c.id.clone()).collect()
}

fn reference(pg: &Pg, db: &str, root: &Path) {
    pg.psql("postgres", &format!("CREATE DATABASE {db}")).unwrap();
    pg.psql(db, &full_script(&Project::open(root).unwrap().schema).unwrap().join("\n\n")).unwrap_or_else(|e| panic!("{db}: {e}"));
}

fn files(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root.join("migrations")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    v.sort();
    v
}

#[test]
fn flyway_fresh_upgrade_and_from_env() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["test"], |_| {});
    let (root, home) = (s.root(), s.config.path());
    prepare(root);
    let project_a = tempfile::tempdir().unwrap();
    copy_dir(root, project_a.path()); // state A, for the reference and for `--from-env`

    // 1. Fresh: baseline on an empty database equals the Project's own script.
    migrate(root, home, &["--baseline"]);
    flyway_ok(&pg, root, "test", &[]);
    reference(&pg, "ref_a", root);
    assert_eq!(diff(&pg, "test", "ref_a"), Vec::<String>::new(), "fresh");

    // 2. Upgrade with data in place.
    pg.psql("test", "INSERT INTO store.category (id, name) VALUES (1, 'books'), (2, 'toys'); INSERT INTO public.\"user\" (email, full_name) VALUES ('a@example.com', 'A'); INSERT INTO public.scratch VALUES (1, 'x');").unwrap();
    edit_to_b(root);
    let o = migrate(root, home, &["--allow-destructive", "--desc", "upgrade"]);
    println!("{o}");
    let list = files(root);
    let conf = list.iter().find(|n| n.ends_with(".conf")).expect("a .conf file");
    assert_eq!(fs::read_to_string(root.join("migrations").join(conf)).unwrap(), "executeInTransaction=false\n");
    flyway_ok(&pg, root, "test", &[]);
    reference(&pg, "ref_b", root);
    assert_eq!(diff(&pg, "test", "ref_b"), Vec::<String>::new(), "upgrade");
    assert_eq!(pg.value("test", "SELECT string_agg(label, ',' ORDER BY id) FROM store.category"), "books,toys");
    assert_eq!(pg.value("test", "SELECT count(*) FROM public.\"user\""), "1");
    pg.psql("test", "INSERT INTO public.address (user_id, line1, city, country) VALUES (1, 'l', 'rome', 'IT')").unwrap();
    assert_eq!(pg.value("test", "SELECT city FROM public.address"), "ROME", "the new trigger works");
    let o = flyway_ok(&pg, root, "test", &[]);
    assert!(o.contains("up to date"), "{o}");
    let before = files(root);
    let (c, o, _) = cli(root, home, &["migrate"]);
    assert!(c == 0 && o.contains("No changes."), "{o}");
    assert_eq!(files(root), before);

    // 4. A destructive change without the flag: exit 1, no file.
    fs::remove_file(find(root, "CREATE TABLE public.scratch2")).unwrap();
    commit(root);
    let (c, _, e) = cli(root, home, &["migrate"]);
    assert!(c == 1 && e.contains("DROP"), "{e}");
    assert_eq!(files(root), before);

    // 3. `--from-env`: the incremental migration against the live database. The Project is the
    // database as read (as after an import), so the comparison has no first-contact noise.
    let live = Setup::new(&pg, &["dev"], |_| {});
    let (root3, home3) = (live.root(), live.config.path());
    pg.psql("dev", &full_script(&Project::open(project_a.path()).unwrap().schema).unwrap().join("\n\n")).unwrap();
    fs::remove_dir_all(root3.join("schema")).unwrap();
    let mut p = Project::open(root3).unwrap();
    p.schema = read(&pg, "dev");
    p.save().unwrap();
    git(root3, &["init", "-q"]);
    for (k, v) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(root3, &["config", k, v]);
    }
    commit(root3);
    edit_to_b(root3);
    let o = migrate(root3, home3, &["--from-env", "dev", "--allow-destructive"]);
    println!("{o}");
    flyway_ok(&pg, root3, "dev", &["-baselineOnMigrate=true"]);
    reference(&pg, "ref_b3", root3);
    assert_eq!(diff(&pg, "dev", "ref_b3"), Vec::<String>::new(), "from-env");
}

/// A function read when it is created needs its views and functions first, also on an empty database.
#[test]
fn flyway_functions_that_read_views() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["test"], |_| {});
    let (root, home) = (s.root(), s.config.path());
    let view = |more: &str| fs::write(root.join("schema/public/low.sql"), format!("CREATE VIEW public.low AS SELECT id{more} FROM public.scratch;\n")).unwrap();
    view("");
    let functions = "CREATE FUNCTION public.over_low() RETURNS bigint LANGUAGE sql BEGIN ATOMIC SELECT count(id) FROM public.low; END;\n
        CREATE FUNCTION public.above() RETURNS bigint LANGUAGE sql BEGIN ATOMIC SELECT public.over_low() + public.base_one(); END;\n
        CREATE FUNCTION public.base_one() RETURNS int LANGUAGE sql AS 'SELECT 1';\n
        CREATE FUNCTION public.all_low() RETURNS SETOF public.low LANGUAGE sql AS 'SELECT * FROM public.low';\n
        CREATE VIEW public.counted AS SELECT public.above() AS n;\n";
    fs::write(root.join("schema/public/read_at_once.sql"), functions).unwrap();
    prepare(root);

    migrate(root, home, &["--baseline"]);
    let of_functions = |v: Vec<String>| v.into_iter().filter(|n| n.starts_with("R__") && ["low", "above", "base", "counted"].iter().any(|w| n.contains(w))).collect::<Vec<_>>();
    let ordered = ["R__00_public.base_one.sql", "R__10_public.low.sql", "R__11_public.all_low.sql", "R__11_public.over_low.sql", "R__12_public.above.sql", "R__13_public.counted.sql"];
    assert_eq!(of_functions(files(root)), ordered);
    flyway_ok(&pg, root, "test", &[]);
    reference(&pg, "ref_a", root);
    assert_eq!(diff(&pg, "test", "ref_a"), Vec::<String>::new(), "fresh");

    // The view changes: what reads it is dropped, and created again after it.
    view(", 2 AS more");
    commit(root);
    migrate(root, home, &["--allow-destructive"]);
    flyway_ok(&pg, root, "test", &[]);
    reference(&pg, "ref_b", root);
    assert_eq!(diff(&pg, "test", "ref_b"), Vec::<String>::new(), "upgrade");

    // Files of a version that gave every function the first place: they move with the next migration.
    let at = |n: &str| root.join("migrations").join(n);
    fs::rename(at("R__11_public.over_low.sql"), at("R__00_public.over_low.sql")).unwrap();
    fs::rename(at("R__12_public.above.sql"), at("R__00_public.above.sql")).unwrap();
    fs::write(root.join("schema/public/other.sql"), "CREATE TABLE public.other (id int);\n").unwrap();
    commit(root);
    migrate(root, home, &[]);
    assert_eq!(of_functions(files(root)), ordered);
    flyway_ok(&pg, root, "test", &["-ignoreMigrationPatterns=*:missing"]);
    for db in ["empty", "ref_c"] {
        if db == "empty" {
            pg.psql("postgres", "CREATE DATABASE empty").unwrap();
            flyway_ok(&pg, root, db, &[]);
        } else {
            reference(&pg, db, root);
        }
    }
    assert_eq!(diff(&pg, "test", "ref_c"), Vec::<String>::new(), "moved");
    assert_eq!(diff(&pg, "empty", "ref_c"), Vec::<String>::new(), "all of them on an empty database");
}

/// A SQLite file, with the foreign keys on: a table made again keeps the rows that refer to it, and a file that
/// fails leaves all as it was and can run again.
#[test]
fn flyway_on_a_sqlite_file() {
    if std::env::var("OPEN_SCHEMA_SKIP_DOCKER").is_ok() {
        return;
    }
    let (project, home, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = project.path();
    Project::create_for(open_schema_core::dialect::Dialect::Sqlite, root, "library").unwrap();
    fs::create_dir_all(root.join("schema/main")).unwrap();
    let author = root.join("schema/main/author.sql");
    fs::write(&author, "CREATE TABLE author (\n  id INTEGER PRIMARY KEY,\n  born TEXT\n);\n\nCREATE TRIGGER author_born AFTER INSERT ON author BEGIN\n  UPDATE author SET born = CASE WHEN new.born = '' THEN NULL ELSE new.born END WHERE id = new.id;\nEND;\n").unwrap();
    fs::write(root.join("schema/main/book.sql"), "CREATE TABLE book (\n  id INTEGER PRIMARY KEY,\n  author_id INTEGER REFERENCES author (id) ON DELETE CASCADE\n);\n\nCREATE VIEW known AS SELECT id, born FROM author WHERE born IS NOT NULL;\n").unwrap();
    git(root, &["init", "-q"]);
    for (k, v) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(root, &["config", k, v]);
    }
    commit(root);

    let file = data.path().join("library.db");
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch("CREATE TABLE t (a); DROP TABLE t;").unwrap(); // the file is there, and it is ours
    #[cfg(unix)]
    for p in [data.path(), &file] {
        // The user of the container may be another one.
        fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
    }
    let flyway = || {
        let name = format!("os-flyway-test-sqlite-{}", std::process::id());
        let (sql, at) = (format!("{}:/flyway/sql:ro", root.join("migrations").display()), format!("{}:/data", data.path().display()));
        let o = docker(&["run", "--rm", "--name", &name, "-v", &sql, "-v", &at, IMAGE, "-url=jdbc:sqlite:/data/library.db?foreign_keys=on", "migrate"], "");
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let state = || db.query_row("SELECT (SELECT group_concat(typeof(born)) FROM author), (SELECT count(*) FROM book), (SELECT count(*) FROM known)", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).unwrap();

    migrate(root, home.path(), &["--baseline"]);
    let (ok, out) = flyway();
    assert!(ok, "{out}");
    db.execute_batch("INSERT INTO author (born) VALUES ('1815'), (''); INSERT INTO book VALUES (1, 1), (2, 2);").unwrap();
    assert_eq!(state(), ("text,null".into(), 2, 1));

    let text = fs::read_to_string(&author).unwrap();
    fs::write(&author, text.replace("born TEXT", "born INTEGER NOT NULL")).unwrap();
    commit(root);
    migrate(root, home.path(), &["--desc", "years"]);
    let (ok, out) = flyway();
    assert!(!ok && out.contains("NOT NULL constraint failed: author.born"), "{out}");
    assert_eq!(state(), ("text,null".into(), 2, 1));

    db.execute_batch("UPDATE author SET born = '1912' WHERE born IS NULL;").unwrap();
    let (ok, out) = flyway();
    assert!(ok, "{out}");
    assert_eq!(state(), ("integer,integer".into(), 2, 2));
    let (ok, out) = flyway();
    assert!(ok && out.contains("up to date"), "{out}");
}

/// A trigger that is only disabled, and then enabled: its file creates it again.
#[test]
fn flyway_disables_a_trigger() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["test"], |_| {});
    let (root, home) = (s.root(), s.config.path());
    prepare(root);
    fs::write(root.join("schema/public/functions/nothing.sql"), "CREATE FUNCTION public.nothing() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$;\n").unwrap();
    let file = find(root, "CREATE TABLE public.scratch (");
    let table = fs::read_to_string(&file).unwrap();
    let with = |more: &str| fs::write(&file, format!("{table}\nCREATE TRIGGER quiet BEFORE INSERT ON public.scratch FOR EACH ROW EXECUTE FUNCTION public.nothing();\n{more}")).unwrap();
    with("");
    commit(root);
    migrate(root, home, &["--baseline"]);
    flyway_ok(&pg, root, "test", &[]);
    for (i, (more, state)) in [("ALTER TABLE public.scratch DISABLE TRIGGER quiet;\n", "D"), ("", "O")].into_iter().enumerate() {
        with(more);
        commit(root);
        migrate(root, home, &["--allow-destructive", "--desc", &format!("state{i}")]);
        flyway_ok(&pg, root, "test", &[]);
        assert_eq!(pg.value("test", "SELECT tgenabled FROM pg_trigger WHERE tgname = 'quiet'"), state);
        // On an empty database too.
        let fresh = format!("fresh{i}");
        pg.psql("postgres", &format!("CREATE DATABASE {fresh}")).unwrap();
        flyway_ok(&pg, root, &fresh, &[]);
        assert_eq!(diff(&pg, "test", &fresh), Vec::<String>::new());
    }
}
