//! `diff`, `plan`, `apply` and `sync` against a real Postgres 18 (Docker), through `run_with` with
//! a private environment: nothing here reads the real HOME, config or pgpass.
//! Set OPEN_SCHEMA_SKIP_DOCKER=1 to skip.

#[path = "../../pg/tests/common/mod.rs"]
mod common;

use common::{Pg, Setup};
use open_schema_core::ops::ModelOp;
use open_schema_core::model::QName;
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use serde_json::Value;
use std::path::PathBuf;

const PASSWORD: &str = "s3cr3t-xyz";

struct Run {
    code: i32,
    out: String,
    err: String,
}

struct Cli<'a> {
    s: &'a Setup,
    vars: Vec<(String, String)>,
}

impl<'a> Cli<'a> {
    fn new(s: &'a Setup) -> Self {
        let home = s.config.path().to_string_lossy().to_string();
        Cli { s, vars: vec![("HOME".into(), home.clone()), ("XDG_CONFIG_HOME".into(), home), ("PGPASSFILE".into(), s.config.path().join("no-pgpass").to_string_lossy().to_string())] }
    }

    fn with(mut self, k: &str, v: impl Into<String>) -> Self {
        self.vars.retain(|(x, _)| x != k);
        self.vars.push((k.into(), v.into()));
        self
    }

    fn run(&self, args: &[&str]) -> Run {
        let args: Vec<String> = ["--project", self.s.root().to_str().unwrap()].iter().chain(args).map(|a| a.to_string()).collect();
        let vars = self.vars.clone();
        let env = move |k: &str| vars.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        let (mut out, mut err) = (vec![], vec![]);
        let code = open_schema_cli::run_with(&args, self.s.root(), &env, &mut out, &mut err);
        Run { code, out: String::from_utf8(out).unwrap(), err: String::from_utf8(err).unwrap() }
    }
}

fn edit(s: &Setup, ops: Vec<ModelOp>) {
    let mut session = Session::new(Project::open(s.root()).unwrap());
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    assert!(session.save().unwrap().conflicts.is_empty());
}

fn tables(pg: &Pg, db: &str) -> String {
    pg.value(db, "SELECT count(*) FROM pg_tables WHERE schemaname IN ('public', 'store')")
}

#[test]
fn diff_plan_apply_on_an_unprotected_environment() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "test", "prod"], |_| {});
    let cli = Cli::new(&s);

    let r = cli.run(&["diff", "--env", "dev"]);
    assert_eq!(r.code, 1, "{}{}", r.out, r.err);
    assert!(r.out.contains("to align"), "{}", r.out);
    let r = cli.run(&["--json", "diff", "--env", "dev"]);
    assert_eq!(r.code, 1);
    let v: Value = serde_json::from_str(&r.out).unwrap();
    assert!(v["comparison"]["changes"].as_array().is_some_and(|c| !c.is_empty()));
    assert_eq!(v["database"], "dev");

    let r = cli.run(&["plan", "--env", "dev"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("CREATE TABLE") && r.out.contains("store.product"), "{}", r.out);
    let r = cli.run(&["--json", "plan", "--env", "dev"]);
    let v: Value = serde_json::from_str(&r.out).unwrap();
    assert!(v["plan"]["steps"].as_array().is_some_and(|c| !c.is_empty()) && v["script"].as_str().is_some_and(|x| x.contains("CREATE TABLE")));
    assert_eq!(tables(&pg, "dev"), "0", "plan must not write");

    let r = cli.run(&["apply", "--env", "dev"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert_ne!(tables(&pg, "dev"), "0");
    let r = cli.run(&["diff", "--env", "dev"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let r = cli.run(&["apply", "--env", "dev"]);
    assert_eq!((r.code, r.out.trim()), (0, "Nothing to apply"));
    let r = cli.run(&["--json", "apply", "--env", "dev"]);
    let v: Value = serde_json::from_str(&r.out).unwrap_or_else(|e| panic!("{e}: {}", r.out));
    assert_eq!((r.code, &v["ok"], &v["steps"]), (0, &Value::Bool(true), &Value::Array(vec![])));

    // A change in the database shows up again.
    pg.psql("dev", "ALTER TABLE store.product ALTER COLUMN name SET DEFAULT 'n'").unwrap();
    let r = cli.run(&["diff", "--env", "dev"]);
    assert_eq!(r.code, 1);
    assert!(r.out.contains("database"), "{}", r.out);
}

#[test]
fn protected_environment_needs_the_database_name() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "prod"], |_| {});
    let cli = Cli::new(&s);
    let r = cli.run(&["apply", "--env", "prod"]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    assert!(r.err.contains("--confirm prod"), "{}", r.err);
    let r = cli.run(&["apply", "--env", "prod", "--confirm", "dev"]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    assert_eq!(tables(&pg, "prod"), "0");
    let r = cli.run(&["apply", "--env", "prod", "--confirm", "prod"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert_ne!(tables(&pg, "prod"), "0");
    // A protected environment without SSL gives a warning: with --json it is in the JSON.
    edit(&s, vec![ModelOp::DropColumn { table: QName::new("public", "user"), column: "tags".into() }]);
    let r = cli.run(&["--json", "apply", "--env", "prod", "--confirm", "prod", "--allow-destructive"]);
    let v: Value = serde_json::from_str(&r.out).unwrap_or_else(|e| panic!("{e}: {}", r.out));
    assert!(r.code == 0 && v["ok"] == true && v["steps"].as_array().is_some_and(|x| !x.is_empty()), "{v}");
    assert!(v["warnings"][0].as_str().is_some_and(|w| w.contains("SSL")), "{v}");
}

#[test]
fn destructive_plans_and_read_only_datasources_are_refused() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "test"], |ds| ds.read_only = ds.id == "test");
    let cli = Cli::new(&s);
    assert_eq!(cli.run(&["apply", "--env", "dev"]).code, 0);
    edit(&s, vec![ModelOp::DropColumn { table: QName::new("public", "user"), column: "tags".into() }]);
    let r = cli.run(&["apply", "--env", "dev"]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    assert!(r.err.contains("--allow-destructive") && r.err.contains("DROP COLUMN"), "{}", r.err);
    assert_eq!(pg.value("dev", "SELECT count(*) FROM information_schema.columns WHERE table_name = 'user' AND column_name = 'tags'"), "1");
    let r = cli.run(&["apply", "--env", "dev", "--allow-destructive"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert_eq!(pg.value("dev", "SELECT count(*) FROM information_schema.columns WHERE table_name = 'user' AND column_name = 'tags'"), "0");

    let r = cli.run(&["apply", "--env", "test"]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    assert!(r.err.contains("read-only"), "{}", r.err);
    assert_eq!(tables(&pg, "test"), "0");
    // Reading is still fine.
    assert_eq!(cli.run(&["plan", "--env", "test"]).code, 0);
    assert_eq!(cli.run(&["diff", "--env", "test"]).code, 1);
}

#[test]
fn sync_imports_and_reports_conflicts() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let cli = Cli::new(&s);
    assert_eq!(cli.run(&["apply", "--env", "dev"]).code, 0);

    pg.psql("dev", "ALTER TABLE public.\"user\" ADD COLUMN nick text").unwrap();
    let r = cli.run(&["sync", "--env", "dev"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert!(r.out.contains("Imported 1 changes"), "{}", r.out);
    assert!(std::fs::read_to_string(s.root().join("schema/public/user.sql")).unwrap().contains("nick"));
    assert_eq!(cli.run(&["diff", "--env", "dev"]).code, 0);

    // The same column changed on both sides is a conflict: left alone, exit 1.
    edit(&s, vec![ModelOp::AlterColumn { table: QName::new("public", "user"), column: "nick".into(), update: open_schema_core::ops::ColumnUpdate { data_type: Some("varchar(20)".into()), ..Default::default() } }]);
    pg.psql("dev", "ALTER TABLE public.\"user\" ALTER COLUMN nick TYPE varchar(30)").unwrap();
    let r = cli.run(&["sync", "--env", "dev"]);
    assert_eq!(r.code, 1, "{}{}", r.out, r.err);
    assert!(r.out.contains("conflict not imported"), "{}", r.out);
    assert!(std::fs::read_to_string(s.root().join("schema/public/user.sql")).unwrap().contains("varchar(20)"));
}

#[test]
fn wrong_usage_and_unreachable_hosts() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "down"], |ds| {
        if ds.id == "down" {
            ds.port = 1;
        }
    });
    let cli = Cli::new(&s);
    for args in [&["diff"][..], &["diff", "--env", "nope"], &["plan", "--env", "nope"], &["apply", "--env", "nope"], &["sync", "--env", "nope"]] {
        assert_eq!(cli.run(args).code, 2, "{args:?}");
    }
    // `test` is a Project environment (default) with no datasource linked.
    let r = cli.run(&["diff", "--env", "test"]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(r.err.contains("No datasource"), "{}", r.err);
    let r = cli.run(&["diff", "--env", "down"]);
    assert_eq!(r.code, 2, "{}", r.err); // `down` is not a Project environment
    let mut targets = open_schema_core::datasource::Targets::load(s.root()).unwrap();
    targets.set("test", Some("down"));
    targets.save(s.root()).unwrap();
    let r = cli.run(&["diff", "--env", "test"]);
    assert_eq!(r.code, 3, "{}{}", r.out, r.err);
    // No config folder content at all: the datasource is not found.
    let r = Cli::new(&s).with("HOME", s.root().join("empty").to_string_lossy()).with("XDG_CONFIG_HOME", s.root().join("empty").to_string_lossy()).run(&["diff", "--env", "dev"]);
    assert_eq!(r.code, 2, "{}", r.err);
}

#[test]
fn the_password_never_reaches_the_output() {
    let Some(pg) = Pg::start(Some(PASSWORD)) else { return };
    let s = Setup::new(&pg, &["dev", "prod"], |_| {});
    let pgpass: PathBuf = s.config.path().join("pgpass");
    std::fs::write(&pgpass, format!("127.0.0.1:{}:*:postgres:{PASSWORD}\n", pg.port)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pgpass, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let cli = Cli::new(&s).with("PGPASSFILE", pgpass.to_string_lossy());
    let mut all = String::new();
    let mut check = |r: Run, code: i32| {
        assert_eq!(r.code, code, "{}{}", r.out, r.err);
        all.push_str(&r.out);
        all.push_str(&r.err);
    };
    check(cli.run(&["diff", "--env", "dev"]), 1);
    check(cli.run(&["--json", "diff", "--env", "dev"]), 1);
    check(cli.run(&["--json", "plan", "--env", "dev"]), 0);
    check(cli.run(&["apply", "--env", "dev"]), 0);
    check(cli.run(&["--json", "apply", "--env", "prod", "--confirm", "prod"]), 0);
    check(cli.run(&["sync", "--env", "dev"]), 0);
    // The environment variable works too, and a wrong password is a connection error.
    let by_var = Cli::new(&s).with("OPEN_SCHEMA_PASSWORD_DEV", PASSWORD);
    check(by_var.run(&["diff", "--env", "dev"]), 0);
    let wrong = Cli::new(&s).with("OPEN_SCHEMA_PASSWORD_DEV", "wr0ng-pw-abc");
    let r = wrong.run(&["diff", "--env", "dev"]);
    assert!(r.err.contains("password"), "{}", r.err);
    check(r, 3);
    assert!(!all.contains(PASSWORD) && !all.contains("wr0ng-pw-abc"), "{all}");
    assert_ne!(tables(&pg, "prod"), "0");
}

/// A file that cannot be read hides its objects: without this check they look removed from the Project.
#[test]
fn a_file_that_cannot_be_read_stops_everything_that_compares() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let cli = Cli::new(&s);
    assert_eq!(cli.run(&["apply", "--env", "dev"]).code, 0);
    let before = tables(&pg, "dev");
    let file = s.root().join("schema/store/product.sql");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("<<<<<<< HEAD\n{text}=======\n{text}>>>>>>> other\n")).unwrap();
    for args in [&["diff", "--env", "dev"][..], &["plan", "--env", "dev"], &["apply", "--env", "dev", "--allow-destructive"], &["sync", "--env", "dev"], &["ddl"]] {
        let r = cli.run(args);
        assert_eq!((r.code, r.out.as_str()), (3, ""), "{args:?}: {}", r.err);
        assert!(r.err.contains("schema/store/product.sql"), "{args:?}: {}", r.err);
    }
    assert_eq!(tables(&pg, "dev"), before);
    std::fs::write(&file, text).unwrap();
    assert_eq!(cli.run(&["diff", "--env", "dev"]).code, 0);
}

#[test]
fn uncommitted_files_have_their_own_names() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(dir.path()).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap().status.success());
    let list = || open_schema_db::flow::uncommitted(dir.path());
    std::fs::create_dir(dir.path().join("schema")).unwrap();
    for f in ["schema/città.sql", "schema/a.sql", "open-schema.yaml", "other.txt"] {
        std::fs::write(dir.path().join(f), "x\n").unwrap();
    }
    assert!(list().is_empty(), "outside Git");
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    assert!(list().is_empty());
    for f in ["schema/città.sql", "schema/new one.sql", "other.txt"] {
        std::fs::write(dir.path().join(f), "y\n").unwrap();
    }
    git(&["mv", "schema/a.sql", "schema/b.sql"]);
    assert_eq!(list(), ["schema/b.sql", "schema/città.sql", "schema/new one.sql"]);
}
