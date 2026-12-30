//! What is looked at before anything runs, on real files: rows that do not fit stop Apply, values that change are
//! said, and a copy of the database is made first.

use open_schema_core::compare::{compare, follow_names, CompareOptions};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::dialect::Dialect;
use open_schema_core::plan::{plan, script, Plan, PlanOptions};
use open_schema_db::apply::{execute, impacts, Outcome};
use open_schema_db::driver::Driver;
use open_schema_sqlite::Sqlite;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

fn datasource(path: &Path) -> Datasource {
    Datasources::parse(&format!("datasources:\n- id: x\n  dialect: sqlite\n  path: '{}'\n", path.display())).unwrap().datasources.remove(0)
}

fn file(name: &str, sql: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    Connection::open(&path).unwrap().execute_batch(sql).unwrap();
    (dir, path)
}

async fn apply(path: &Path, project: &str, o: &PlanOptions) -> (Plan, Result<Outcome, String>) {
    let ds = datasource(path);
    let project = Dialect::Sqlite.language().unwrap().read("schema/main/f.sql", project).unwrap().0;
    let mut reader = Sqlite.read(&ds, None).await.unwrap();
    let mut now = reader.schema(&ds, &[], true).await.unwrap().schema;
    follow_names(&project, &mut now);
    let co = || CompareOptions { ds: &ds, manage_grants: true, ignore: vec![], lint_errors: Default::default() };
    let cmp = compare(&project, &now, None, &co()).unwrap();
    let ids: Vec<String> = cmp.changes.iter().map(|c| c.id.clone()).collect();
    let mut p = plan(&project, &now, &cmp, &ids, o, &co(), Some(rusqlite::version())).unwrap();
    impacts(&mut *reader, &mut p).await.unwrap();
    let mut w = Sqlite.write(&ds, None).await.unwrap();
    let o = execute(&mut *w, &ds, false, None, &p, o).await;
    (p, o)
}

/// The other files in the folder of the database.
fn others(path: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|f| f.unwrap().path()).filter(|p| p != path).collect();
    all.sort();
    all
}

fn number(path: &Path, sql: &str) -> i64 {
    Connection::open(path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn rows_that_do_not_fit_stop_everything_before_it_starts() {
    let (_dir, path) = file("shop.db", "CREATE TABLE t (a INT, b TEXT); INSERT INTO t VALUES (1, 'x'), (1, NULL), (2, NULL);");
    let before = std::fs::read(&path).unwrap();
    let (p, o) = apply(&path, "CREATE TABLE t (a INT CONSTRAINT k UNIQUE, b TEXT NOT NULL);", &PlanOptions::default()).await;
    assert_eq!(o.unwrap_err(), "Rows to correct before applying:\n2 rows of t with NULL in b\n2 rows of t with repeated values in a");
    assert!(others(&path).is_empty() && std::fs::read(&path).unwrap() == before, "not even the copy is made");
    assert_eq!(p.rebuilds[0].rows, Some(3));
    let text = script(&p, "x", &PlanOptions::default());
    assert!(text.contains("-- REBUILD of the table main.t, rows to copy: 3\n") && text.contains("-- 2 rows of t with NULL in b — 2 rows of t with repeated values in a\nINSERT OR ABORT"), "{text}");
}

#[tokio::test]
async fn a_value_that_changes_is_said_and_the_copy_has_it() {
    let (_dir, path) = file("shop.db", "CREATE TABLE t (a TEXT); INSERT INTO t (rowid, a) VALUES (4, '007'), (9, '12');");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (p, o) = apply(&path, "CREATE TABLE t (a INT);", &PlanOptions::default()).await;
    let changing: Vec<&str> = p.steps.iter().filter(|s| s.destructive).map(|s| s.note.as_deref().unwrap()).collect();
    assert_eq!(changing, ["1 row of t with a value in a that changes, written as INT"]);
    let o = o.unwrap();
    let copy = PathBuf::from(o.backup.unwrap());
    assert!(o.ok && others(&path) == [copy.clone()], "{copy:?}");
    let name = copy.file_name().unwrap().to_str().unwrap();
    let date = name.strip_prefix("shop.backup-").and_then(|n| n.strip_suffix(".db")).unwrap();
    assert!(date.len() == 17 && date.chars().filter(|c| *c == '-').count() == 3, "{name}");
    assert_eq!(number(&copy, "SELECT count(*) FROM t WHERE rowid = 4 AND a = '007'"), 1);
    assert_eq!(number(&path, "SELECT a FROM t WHERE rowid = 4"), 7);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600, "nobody else can read it");
    }
}

#[tokio::test]
async fn the_copy_is_made_when_it_is_needed_and_wanted() {
    let sql = "CREATE TABLE t (a INT, b INT); INSERT INTO t VALUES (1, 2);";
    let off = PlanOptions { backup: false, ..PlanOptions::default() };
    // In place and nothing lost; a column dropped in place; the same without the copy.
    for (project, o, copies) in [("CREATE TABLE t (a INT, b INT, c INT);", &PlanOptions::default(), 0), ("CREATE TABLE t (a INT);", &PlanOptions::default(), 1), ("CREATE TABLE t (a INT);", &off, 0)] {
        let (_dir, path) = file("shop", sql);
        let (_, o) = apply(&path, project, o).await;
        assert!(o.unwrap().ok);
        assert_eq!(others(&path).len(), copies, "{project}");
    }
}

/// Two in the same second, a file with the journal in WAL mode, and one reached with a link.
#[tokio::test]
async fn no_copy_takes_the_place_of_another() {
    let (_dir, path) = file("shop.db", "PRAGMA journal_mode = WAL; CREATE TABLE t (a INT); INSERT INTO t VALUES (1);");
    let mut w = Sqlite.write(&datasource(&path), None).await.unwrap();
    let mut copies = vec![];
    for _ in 0..3 {
        copies.push(PathBuf::from(w.backup().await.unwrap()));
    }
    copies.dedup();
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|c| number(c, "SELECT count(*) FROM t") == 1), "{copies:?}");
    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("link.db");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let copy = Sqlite.write(&datasource(&link), None).await.unwrap().backup().await.unwrap();
        assert_eq!(Path::new(&copy).parent(), path.canonicalize().unwrap().parent());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn without_the_copy_nothing_changes() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, path) = file("shop.db", "CREATE TABLE t (a INT, b INT); INSERT INTO t VALUES (1, 2);");
    let mode = |m| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    // Root writes everywhere.
    let anywhere = std::fs::write(dir.path().join("probe"), "").is_ok();
    let (_, o) = apply(&path, "CREATE TABLE t (a INT);", &PlanOptions::default()).await;
    mode(0o700);
    if !anywhere {
        let e = o.unwrap_err();
        assert!(e.starts_with("Backup failed, the database was not changed: ") && e.contains("shop.backup-"), "{e}");
        assert_eq!(number(&path, "SELECT b FROM t"), 2);
    }
}
