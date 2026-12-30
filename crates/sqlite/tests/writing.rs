//! The connection that writes, on files that other programs use too.

use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::plan::{Phase, Plan, PlanOptions, Step};
use open_schema_db::apply::execute;
use open_schema_db::driver::{Driver, Writer};
use open_schema_sqlite::Sqlite;
use rusqlite::Connection;
use std::path::Path;

fn datasource(path: &Path) -> Datasource {
    Datasources::parse(&format!("datasources:\n- id: x\n  dialect: sqlite\n  path: '{}'\n", path.display())).unwrap().datasources.remove(0)
}

struct Case {
    _dir: tempfile::TempDir,
    ds: Datasource,
    other: Connection,
}

impl Case {
    fn new(sql: &str) -> Case {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.db");
        let other = Connection::open(&path).unwrap();
        other.execute_batch(sql).unwrap();
        Case { ds: datasource(&path), _dir: dir, other }
    }

    /// A connection that has read the schema, as Apply does.
    async fn writer(&self) -> Box<dyn Writer> {
        let mut w = Sqlite.write(&self.ds, None).await.unwrap();
        w.schema(&self.ds, &[], true).await.unwrap();
        w
    }

    fn tables(&self) -> String {
        self.other.query_row("SELECT group_concat(name) FROM sqlite_schema", [], |r| r.get::<_, Option<String>>(0)).unwrap().unwrap_or_default()
    }
}

fn plan(sql: &[&str]) -> Plan {
    let step = |s: &&str| Step { sql: s.to_string(), item: None, destructive: false, note: None, phase: Phase::Inside, restores: false, impact: None };
    Plan { steps: sql.iter().map(step).collect(), ..Plan::default() }
}

#[tokio::test]
async fn a_file_in_use_stays_as_it_is() {
    for journal in ["DELETE", "WAL"] {
        let c = Case::new(&format!("PRAGMA journal_mode = {journal}; CREATE TABLE t (a);"));
        let mut w = c.writer().await;
        c.other.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1);").unwrap();
        let start = std::time::Instant::now();
        let e = execute(&mut *w, &c.ds, false, None, &plan(&["CREATE TABLE u (a);"]), &PlanOptions::default()).await.unwrap_err();
        assert!(e.contains("is in use by another program: nothing was changed") && e.contains("shop.db"), "{journal}: {e}");
        // It waited, but not for long.
        assert!((2..10).contains(&start.elapsed().as_secs()), "{journal}: {:?}", start.elapsed());
        c.other.execute_batch("COMMIT").unwrap();
        assert_eq!(c.tables(), "t");
        // Free again, it can be written.
        assert!(execute(&mut *w, &c.ds, false, None, &plan(&["CREATE TABLE u (a);"]), &PlanOptions::default()).await.unwrap().ok);
        assert_eq!(c.tables(), "t,u");
    }
}

#[tokio::test]
async fn a_change_between_the_reading_and_the_lock_stops_everything() {
    let c = Case::new("CREATE TABLE t (a);");
    let mut w = c.writer().await;
    c.other.execute_batch("ALTER TABLE t ADD COLUMN b").unwrap();
    let e = execute(&mut *w, &c.ds, false, None, &plan(&["CREATE TABLE u (a);"]), &PlanOptions::default()).await.unwrap_err();
    assert_eq!(e, "The database changed after the comparison: build the plan again");
    // The file is free, and rows are not the schema.
    c.other.execute_batch("INSERT INTO t VALUES (1, 2)").unwrap();
    let mut w = c.writer().await;
    c.other.execute_batch("INSERT INTO t VALUES (3, 4)").unwrap();
    assert!(execute(&mut *w, &c.ds, false, None, &plan(&["CREATE TABLE u (a);"]), &PlanOptions::default()).await.unwrap().ok);
}

#[tokio::test]
async fn there_is_always_one_transaction() {
    let c = Case::new("CREATE TABLE t (a);");
    let apart = PlanOptions { single_transaction: false, ..PlanOptions::default() };
    let o = execute(&mut *c.writer().await, &c.ds, false, None, &plan(&["INSERT INTO t VALUES (1), (2);", "CREATE TABLE u (a);", "DROP TABLE nope;"]), &apart).await.unwrap();
    assert!(!o.ok && o.steps[0].rows == Some(2) && o.steps[1].rows.is_none(), "{o:?}");
    assert_eq!(o.steps[2].error.as_deref(), Some("no such table: nope"));
    assert_eq!((c.tables(), c.other.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0)).unwrap()), ("t".into(), 0));
}

#[tokio::test]
async fn a_commit_that_fails_leaves_nothing_open() {
    let c = Case::new("CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE t (a REFERENCES p DEFERRABLE INITIALLY DEFERRED);");
    let mut w = c.writer().await;
    let o = execute(&mut *w, &c.ds, false, None, &plan(&["INSERT INTO t VALUES (1);"]), &PlanOptions::default()).await.unwrap();
    assert!(!o.ok && o.steps[1].error.as_deref() == Some("FOREIGN KEY constraint failed"), "{o:?}");
    assert!(execute(&mut *w, &c.ds, false, None, &plan(&["CREATE TABLE u (a);"]), &PlanOptions::default()).await.unwrap().ok);
}

#[tokio::test]
async fn it_writes_only_to_the_file_it_opened() {
    let c = Case::new("CREATE TABLE t (a);");
    let beside = c.ds.file().unwrap().with_file_name("other.db");
    let o = execute(&mut *c.writer().await, &c.ds, false, None, &plan(&[&format!("ATTACH '{}' AS o;", beside.display())]), &PlanOptions::default()).await.unwrap();
    assert!(!o.ok && !beside.exists(), "{o:?}");
    let missing = datasource(&beside);
    assert!(Sqlite.write(&missing, None).await.err().unwrap().contains("does not exist"));
    assert!(!beside.exists());
}
