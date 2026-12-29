//! Introspection round trip against a throwaway Postgres 18 (SPEC §12, milestone 5).
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

use open_schema_core::compare::{compare, CompareOptions};
use open_schema_core::datasource::Datasource;
use open_schema_core::ddl::full_script;
use open_schema_core::model::{Schema, Severity};
use open_schema_core::project::Project;
use open_schema_pg::connect::{connect, Reader};
use open_schema_pg::driver::Postgres;
use open_schema_pg::introspect::introspect;
use open_schema_db::secret::{Keyring, Secrets};
use std::collections::BTreeSet;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Pg {
    id: String,
    port: u16,
}

impl Pg {
    fn start() -> Option<Self> {
        // Empty counts as unset: CI passes an empty value on Linux.
        if std::env::var("OPEN_SCHEMA_SKIP_DOCKER").is_ok_and(|v| !v.is_empty()) {
            return None;
        }
        let out = Command::new("docker")
            .args(["run", "-d", "--rm", "-p", "127.0.0.1::5432", "-e", "POSTGRES_PASSWORD=x", "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "postgres:18-alpine"])
            .output()
            .expect("docker is required for this test (set OPEN_SCHEMA_SKIP_DOCKER=1 to skip)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let id = String::from_utf8(out.stdout).unwrap().trim().to_string();
        let mapped = Command::new("docker").args(["port", &id, "5432/tcp"]).output().unwrap();
        let text = String::from_utf8(mapped.stdout).unwrap();
        let port = text.lines().next().and_then(|l| l.rsplit(':').next()).and_then(|p| p.trim().parse().ok()).expect("published port");
        let pg = Pg { id, port };
        let start = Instant::now();
        // The image restarts the server once after init; wait until a real query works.
        while pg.psql("postgres", "SELECT 1").is_err() {
            assert!(start.elapsed() < Duration::from_secs(60), "postgres did not start");
            std::thread::sleep(Duration::from_millis(500));
        }
        Some(pg)
    }

    fn psql(&self, db: &str, script: &str) -> Result<String, String> {
        let mut child = Command::new("docker")
            .args(["exec", "-i", &self.id, "psql", "-U", "postgres", "-d", db, "-v", "ON_ERROR_STOP=1", "-q", "-X", "-At", "-h", "127.0.0.1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into()) } else { Err(String::from_utf8_lossy(&out.stderr).into()) }
    }

    fn datasource(&self, db: &str) -> Datasource {
        let mut ds: Datasource = serde_json::from_value(serde_json::json!({ "id": "t", "host": "127.0.0.1", "port": self.port, "database": db, "user": "postgres", "ssl": "disable" })).unwrap();
        ds.keyring = false;
        ds
    }

    async fn connect(&self, db: &str) -> (Reader, Datasource) {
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
        let ds = self.datasource(db);
        let env = |_: &str| None;
        let secrets = Secrets { keyring: &NoKeyring, pgpass: None, env: &env };
        (connect(&ds, &secrets).await.unwrap(), ds)
    }
}

impl Drop for Pg {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", "-v", &self.id]).output();
    }
}

/// What a Project keeps: no file placement, no owners and privileges of functions, opaque statements in a fixed order.
fn canonical(mut s: Schema) -> Schema {
    s.table_sources.clear();
    s.function_rights.clear();
    s.type_owners.clear();
    s.opaque.iter_mut().for_each(|o| o.source = None);
    s.opaque.sort_by_key(|o| (o.kind.clone(), o.name.clone(), o.sql.clone()));
    s
}

fn changes(a: &Schema, b: &Schema, ds: &Datasource) -> usize {
    let o = CompareOptions { ds, manage_grants: true, ignore: vec![], lint_errors: BTreeSet::new() };
    compare(a, b, None, &o).unwrap().changes.len()
}

async fn round_trip(name: &str) {
    let dir = format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let project = Project::open(&dir).unwrap();
    let Some(pg) = Pg::start() else { return };
    pg.psql("postgres", &full_script(&project.schema).unwrap().join("\n\n")).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (mut c1, ds1) = pg.connect("postgres").await;
    let (r1, warnings) = introspect(&mut c1, &ds1, true).await.unwrap();
    println!("{name}: {} tables, {} opaque, warnings {warnings:?}", r1.tables.len(), r1.opaque.len());
    assert!(warnings.iter().all(|w| w.contains("aggregates")), "{warnings:?}"); // pagila has an aggregate

    // R1 written as a Project and reopened is R1.
    let tmp = tempfile::tempdir().unwrap();
    let mut written = Project::create(tmp.path(), "rt").unwrap();
    written.schema = r1.clone();
    written.save().unwrap();
    let reopened = Project::open(tmp.path()).unwrap();
    let errors: Vec<_> = reopened.issues.iter().filter(|i| i.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(canonical(reopened.schema), canonical(r1.clone()));

    // R1 applied to an empty database reads back the same.
    pg.psql("postgres", "CREATE DATABASE db2").unwrap();
    // Aggregates are not read (reported as warnings): put the fixture's back before the first view.
    let mut stmts = full_script(&r1).unwrap();
    let aggregates: Vec<String> = project.schema.opaque.iter().filter(|o| o.sql.starts_with("CREATE AGGREGATE")).map(|o| format!("{};", o.sql)).collect();
    let first_view = stmts.iter().position(|s| s.contains("VIEW ")).unwrap_or(stmts.len());
    stmts.splice(first_view..first_view, aggregates);
    let script = stmts.join("\n\n");
    pg.psql("db2", &script).unwrap_or_else(|e| panic!("{name}: R1 does not apply: {e}"));
    let (mut c2, ds2) = pg.connect("db2").await;
    let (r2, warnings) = introspect(&mut c2, &ds2, true).await.unwrap();
    assert!(warnings.iter().all(|w| w.contains("aggregates")), "{warnings:?}"); // pagila has an aggregate
    assert_eq!(changes(&r1, &r2, &ds1), 0, "R1 vs R2");
    println!("{name}: fixture vs R1: {} changes", changes(&project.schema, &r1, &ds1));
}

#[tokio::test]
async fn shop_round_trips() {
    round_trip("shop").await;
}

#[tokio::test]
async fn pagila_round_trips() {
    round_trip("pagila").await;
}

#[tokio::test]
async fn adventureworks_round_trips() {
    round_trip("adventureworks").await;
}

#[tokio::test]
async fn filters_grants_and_read_only() {
    let Some(pg) = Pg::start() else { return };
    pg.psql(
        "postgres",
        "CREATE SCHEMA a; CREATE SCHEMA b; CREATE ROLE reader; CREATE TABLE a.t1 (id int PRIMARY KEY); CREATE TABLE a.t2 (id int); CREATE TABLE b.t3 (id int); \
         CREATE VIEW a.v AS SELECT id FROM a.t1; CREATE FUNCTION a.f() RETURNS int LANGUAGE sql AS 'SELECT 1'; GRANT SELECT ON a.t1 TO reader; GRANT SELECT ON a.v TO PUBLIC;",
    )
    .unwrap();
    let (mut c, mut ds) = pg.connect("postgres").await;

    let (all, _) = introspect(&mut c, &ds, true).await.unwrap();
    let grants = |s: &Schema| s.opaque.iter().filter(|o| o.kind == "grant").map(|o| o.sql.clone()).collect::<Vec<_>>();
    assert_eq!(all.tables.len(), 3);
    assert_eq!(grants(&all), ["GRANT SELECT ON TABLE a.t1 TO reader", "GRANT SELECT ON TABLE a.v TO PUBLIC"]);
    assert!(grants(&introspect(&mut c, &ds, false).await.unwrap().0).is_empty());

    ds.include = vec!["a.*".into()];
    ds.exclude = vec!["a.t2".into(), "a.f".into()];
    let (some, _) = introspect(&mut c, &ds, false).await.unwrap();
    let tables: Vec<String> = some.tables.keys().map(|q| q.to_string()).collect();
    assert_eq!(tables, ["a.t1"]);
    assert!(some.opaque.iter().all(|o| o.kind != "function"), "{:?}", some.opaque);
    assert!(some.opaque.iter().any(|o| o.kind == "view"));

    // Schema names alone (Sync's first step), then only the picked schemas are read.
    let names = open_schema_pg::introspect::schema_names(&mut c).await.unwrap();
    assert_eq!(names, [("a".to_string(), 2), ("b".to_string(), 1), ("public".to_string(), 0)]);
    ds.include = vec![];
    ds.exclude = vec![];
    ds.scope = vec!["b".into(), "x'; DROP TABLE a.t1; --".into()];
    let (scoped, _) = introspect(&mut c, &ds, true).await.unwrap();
    assert_eq!(scoped.tables.keys().map(|q| q.to_string()).collect::<Vec<_>>(), ["b.t3"]);
    assert!(scoped.opaque.iter().all(|o| o.name.as_ref().is_none_or(|n| n.schema == "b")), "{:?}", scoped.opaque);

    // Reading rows: limit, filter, NULLs as None, and a condition cannot write.
    pg.psql("postgres", "INSERT INTO a.t2 VALUES (1),(2),(3),(NULL)").unwrap();
    struct NoKr;
    impl Keyring for NoKr {
        fn get(&self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn set(&self, _: &str, _: &str) -> Result<(), String> { Ok(()) }
        fn delete(&self, _: &str) -> Result<(), String> { Ok(()) }
    }
    let env = |_: &str| None;
    let secrets = Secrets { keyring: &NoKr, pgpass: None, env: &env };
    let t2 = open_schema_core::model::QName::new("a", "t2");
    let all = open_schema_db::flow::read_table(&Postgres, &ds, &secrets, &t2, "", 2).await.unwrap();
    assert_eq!((all.columns.clone(), all.rows.len()), (vec!["id".to_string()], 2));
    let some = open_schema_db::flow::read_table(&Postgres, &ds, &secrets, &t2, "id >= 2 -- trailing comment", 10).await.unwrap();
    assert_eq!(some.rows, [[Some("2".to_string())], [Some("3".to_string())]]);
    let nulls = open_schema_db::flow::read_table(&Postgres, &ds, &secrets, &t2, "id IS NULL", 5).await.unwrap();
    assert_eq!(nulls.rows, [[None]]);
    for bad in ["1=1); DELETE FROM a.t2; --", "id IN (SELECT 1) OR (SELECT count(*) FROM (DELETE FROM a.t2 RETURNING 1) x) > 0", "nope = 1"] {
        assert!(open_schema_db::flow::read_table(&Postgres, &ds, &secrets, &t2, bad, 5).await.is_err(), "{bad}");
    }
    assert_eq!(pg.psql("postgres", "SELECT count(*) FROM a.t2").unwrap().trim(), "4");
    assert!(open_schema_db::flow::read_table(&Postgres, &ds, &secrets, &open_schema_core::model::QName::new("a", "missing"), "", 5).await.is_err());

    // The transaction is read-only and repeatable read.
    let tx = c.read_only().await.unwrap();
    let err = tx.batch_execute("CREATE TABLE a.nope (id int)").await.unwrap_err();
    assert!(err.to_string().contains("read-only") || err.as_db_error().is_some_and(|d| d.message().contains("read-only")), "{err}");
    drop(tx);
    let tx = c.read_only().await.unwrap();
    let level: String = tx.query_one("SHOW transaction_isolation", &[]).await.unwrap().get(0);
    assert_eq!(level, "repeatable read");
    drop(tx);
    assert_eq!(pg.psql("postgres", "SELECT count(*) FROM pg_tables WHERE tablename = 'nope'").unwrap().trim(), "0");
}
