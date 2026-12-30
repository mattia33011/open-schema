//! `sync`, `diff`, `ddl`, `lint` and `docs` on a real SQLite file, through `run_with` with a private environment.

use open_schema_core::datasource::{datasources_path, Datasources, Targets};
use open_schema_core::dialect::Dialect;
use open_schema_core::project::Project;
use serde_json::Value;
use std::path::{Path, PathBuf};

const LIBRARY: &str = include_str!("../../../fixtures/library.sql");

struct Setup {
    dir: tempfile::TempDir,
    db: rusqlite::Connection,
}

impl Setup {
    fn new(sql: &str) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        Project::create_for(Dialect::Sqlite, at.join("project"), "library").unwrap();
        let file = at.join("library.db");
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch(sql).unwrap();
        let all = Datasources::parse(&serde_json::json!({ "datasources": [{ "id": "dev", "dialect": "sqlite", "path": file }] }).to_string()).unwrap();
        all.save(&datasources_path(&|_| Some(at.to_string_lossy().into())).unwrap()).unwrap();
        let mut targets = Targets::default();
        targets.set("dev", Some("dev"));
        targets.save(&at.join("project")).unwrap();
        Setup { dir, db }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("project")
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = ["--project", self.root().to_str().unwrap()].iter().chain(args).map(|a| a.to_string()).collect();
        let home = self.dir.path().to_string_lossy().to_string();
        let env = move |k: &str| ["HOME", "XDG_CONFIG_HOME", "APPDATA"].contains(&k).then(|| home.clone());
        let (mut out, mut err) = (vec![], vec![]);
        let code = open_schema_cli::run_with(&args, Path::new("/"), &env, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    /// Every file of the Project's schema.
    fn paths(&self) -> Vec<PathBuf> {
        let (mut out, mut todo) = (vec![], vec![self.root().join("schema")]);
        while let Some(p) = todo.pop() {
            match std::fs::read_dir(&p) {
                Ok(inside) => todo.extend(inside.map(|e| e.unwrap().path())),
                Err(_) => out.push(p),
            }
        }
        out.sort();
        out
    }

    fn files(&self) -> String {
        self.paths().iter().map(|p| std::fs::read_to_string(p).unwrap()).collect()
    }
}

#[test]
fn a_database_goes_into_the_project_and_comes_back_the_same() {
    let s = Setup::new(LIBRARY);
    let (code, out, err) = s.run(&["diff", "--env", "dev"]);
    assert!(code == 1 && out.contains("library.db, SQLite 3.") && out.contains("table:main.author"), "{out}{err}");
    let (code, out, err) = s.run(&["--json", "sync", "--env", "dev"]);
    let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e} {out}{err}"));
    assert_eq!((code, &v["commented_tables"]), (0, &1.into()), "one table has comments, a view does not count: {out}");
    assert_eq!(s.run(&["diff", "--env", "dev"]).0, 0, "{}", s.run(&["diff", "--env", "dev"]).1);

    // A comment is only of the Project: there is nothing to apply, and importing again keeps it.
    let file = s.paths().into_iter().find(|p| std::fs::read_to_string(p).unwrap().contains("CREATE TABLE author")).unwrap();
    let text = std::fs::read_to_string(&file).unwrap().replace("CREATE TABLE author", "-- @comment Who writes.\nCREATE TABLE author");
    std::fs::write(&file, text).unwrap();
    let (code, out, _) = s.run(&["diff", "--env", "dev"]);
    assert_eq!(code, 0, "{out}");
    s.db.execute_batch("ALTER TABLE author RENAME COLUMN name TO full_name; ALTER TABLE copy ADD COLUMN lent INT; DROP VIEW shelf;").unwrap();
    let (code, out, err) = s.run(&["sync", "--env", "dev"]);
    assert!(code == 0 && out.contains("column:main.copy.lent") && out.contains("tables with -- comments"), "{out}{err}");
    assert!(s.files().contains("-- @comment Who writes.") && s.files().contains("full_name"), "{}", s.files());
    let (code, out, _) = s.run(&["diff", "--env", "dev"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn the_script_makes_the_same_database_and_the_documents_have_it() {
    let s = Setup::new(LIBRARY);
    s.run(&["sync", "--env", "dev"]);
    let (code, sql, err) = s.run(&["ddl"]);
    assert_eq!(code, 0, "{err}");
    let made = Setup::new(&sql);
    made.run(&["sync", "--env", "dev"]);
    assert_eq!(made.files(), s.files());

    let json: Value = serde_json::from_str(&s.run(&["--json", "ddl", "--dialect", "sqlite"]).1).unwrap();
    assert_eq!((json["dialect"].as_str(), json["sql"].as_str()), (Some("sqlite"), Some(sql.as_str())));
    let (code, _, err) = s.run(&["ddl", "--dialect", "postgres"]);
    assert!(code == 2 && err.contains("the Project is for SQLite"), "{err}");

    let (_, out, _) = s.run(&["--json", "lint"]);
    assert!(!out.contains("\"error\"") && out.contains("no-comment"), "{out}");
    let page = s.dir.path().join("docs.html");
    let (code, _, err) = s.run(&["docs", "--out", page.to_str().unwrap()]);
    // A build without the page's template says so.
    if open_schema_cli::docs::TEMPLATE_BUILT {
        assert!(code == 0 && std::fs::read_to_string(&page).unwrap().contains("cheap_book"), "{err}");
    }
}

#[test]
fn a_protected_file_is_changed_only_with_its_name() {
    let s = Setup::new(LIBRARY);
    s.run(&["sync", "--env", "dev"]);
    s.db.execute_batch("INSERT INTO author (name) VALUES ('Ada')").unwrap();
    std::fs::write(s.root().join("open-schema.yaml"), "name: library\ndialect: sqlite\nenvironments:\n- { name: dev, protected: true }\n").unwrap();
    let file = s.paths().into_iter().find(|p| std::fs::read_to_string(p).unwrap().contains("CREATE TABLE author")).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    // One change SQLite makes in place, and one that needs the table to be made again.
    std::fs::write(&file, text.replace("  born int", "  -- @comment Not in the script.\n  email TEXT,\n  born TEXT")).unwrap();

    let (code, out, err) = s.run(&["plan", "--env", "dev"]);
    // Both are in the new table.
    assert!(code == 0 && out.contains("  email TEXT,") && !out.contains("ADD COLUMN") && !out.contains("@comment"), "{out}{err}");
    assert!(out.contains("-- VERIFICATION: Same number of rows in author. It must give 0, otherwise ROLLBACK"), "{out}");
    let (code, _, err) = s.run(&["apply", "--env", "dev", "--confirm", "other.db"]);
    assert!(code == 2 && !err.is_empty(), "{err}");
    let (code, out, err) = s.run(&["apply", "--env", "dev", "--confirm", "library.db"]);
    assert_eq!(code, 0, "{out}{err}");
    let ada = s.db.query_row("SELECT name, email FROM author", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).unwrap();
    assert_eq!(ada, ("Ada".into(), None));
    let (_, out, _) = s.run(&["diff", "--env", "dev"]);
    assert!(out.contains("0 differences"), "{out}");
    // The baseline has the two columns: nothing looks changed in the database.
    let (_, out, _) = s.run(&["sync", "--env", "dev"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap().matches("email").count(), 1, "{out}");
}

#[test]
fn there_are_no_migration_files() {
    let s = Setup::new(LIBRARY);
    let (code, _, err) = s.run(&["migrate", "--baseline"]);
    assert!(code == 2 && err.contains("only for PostgreSQL Projects: this one is for SQLite"), "{err}");
    assert!(!s.root().join("migrations").exists());
}

#[test]
fn rows_that_do_not_fit_stop_apply_and_the_copy_can_be_left_out() {
    let s = Setup::new("CREATE TABLE t (a INT, -- how many\n b TEXT -- which\n); INSERT INTO t VALUES (NULL, '07');");
    s.run(&["sync", "--env", "dev"]);
    let file = s.paths().remove(0);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("a INT", "a TEXT NOT NULL")).unwrap();
    let (code, out, _) = s.run(&["plan", "--env", "dev"]);
    assert!(code == 0 && out.contains("-- REBUILD of the table main.t, rows to copy: 1, -- comments that disappear from the database: 2\n"), "{out}");
    assert!(out.contains("-- First of all make a copy of the database") && out.contains("-- 1 row of t with NULL in a\n"), "{out}");
    let (code, _, err) = s.run(&["apply", "--env", "dev", "--allow-destructive"]);
    assert!(code == 2 && err.contains("Rows to correct before applying:\n1 row of t with NULL in a"), "{err}");

    std::fs::write(&file, text.replace("b TEXT", "b INT")).unwrap();
    let (code, _, err) = s.run(&["apply", "--env", "dev"]);
    assert!(code == 2 && err.contains("--allow-destructive"), "a value changes: {err}");
    let (code, out, err) = s.run(&["apply", "--env", "dev", "--allow-destructive", "--no-backup"]);
    assert!(code == 0 && !out.contains("backup"), "{out}{err}");
    assert_eq!(s.db.query_row("SELECT b FROM t", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
}
