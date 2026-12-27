//! The connection that reads cannot write, whatever it is asked; the one that writes is open only
//! while Apply runs. Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip.

mod common;

use common::{Pg, Setup};
use open_schema_core::datasource::{Datasource, Datasources};
use open_schema_core::model::QName;
use open_schema_core::plan::{Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_db::secret::{Keyring, Secrets};
use open_schema_pg::connect::{connect, Reader};
use open_schema_pg::driver::Postgres;
use open_schema_db::flow::{build_plan, by_env, read_table, run_apply, run_compare, test_connection as test, Compared, Conn};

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

const SECRETS: Secrets<'static> = Secrets { keyring: &NoKeyring, pgpass: None, env: &|_| None };

/// The server's error for `sql`, run on the session after the read-only transaction is over.
async fn refused_outside(c: &mut Reader, sql: &str) -> String {
    let tx = c.read_only().await.unwrap();
    let e = tx.batch_execute(&format!("COMMIT; {sql}")).await.unwrap_err();
    e.as_db_error().unwrap_or_else(|| panic!("{sql}: {e}")).message().to_string()
}

#[tokio::test]
async fn the_reading_session_refuses_to_write() {
    let Some(pg) = Pg::start(None) else { return };
    pg.psql("postgres", "CREATE TABLE t (id int); INSERT INTO t VALUES (1); CREATE FUNCTION w() RETURNS boolean LANGUAGE plpgsql AS $$ BEGIN INSERT INTO public.t VALUES (2); RETURN true; END $$;").unwrap();
    let ds: Datasource = pg.datasource("d", "postgres");
    let mut c = connect(&ds, &SECRETS).await.unwrap();
    let writes = ["INSERT INTO t VALUES (3)", "CREATE TABLE nope (id int)", "SELECT w()"];
    for sql in writes {
        // Its transactions refuse, and the session does outside them.
        let tx = c.read_only().await.unwrap();
        let e = tx.batch_execute(sql).await.unwrap_err();
        assert!(e.as_db_error().unwrap().message().contains("read-only transaction"), "{sql}: {e}");
        tx.rollback().await.unwrap();
        let e = refused_outside(&mut c, sql).await;
        assert!(e.contains("read-only transaction"), "{sql}: {e}");
    }
    // A condition may change a setting, but the rollback takes it back.
    let tx = c.read_only().await.unwrap();
    tx.query("SELECT 1 WHERE set_config('default_transaction_read_only', 'off', false) = 'off'", &[]).await.unwrap();
    tx.rollback().await.unwrap();
    let e = refused_outside(&mut c, writes[0]).await;
    assert!(e.contains("read-only transaction"), "{e}");

    let e = read_table(&Postgres, &ds, &SECRETS, &QName::new("public", "t"), "w()", 5).await.unwrap_err();
    assert!(e.contains("read-only transaction"), "{e}");
    assert_eq!(pg.value("postgres", "SELECT count(*) FROM t"), "1");

    // Test connection tells what the server does, not what this session asked for.
    assert!(!test(&Postgres, &ds, &SECRETS).await.unwrap().read_only);
    pg.psql("postgres", "ALTER DATABASE postgres SET default_transaction_read_only = on").unwrap();
    assert!(test(&Postgres, &ds, &SECRETS).await.unwrap().read_only);
}

async fn planned(s: &Setup, project: &Project, env: &str) -> (Conn, Compared, Plan) {
    let target = by_env(project, &Datasources::load(&s.datasources()).unwrap(), env).unwrap();
    let (mut conn, c) = run_compare(&Postgres, project, target, &SECRETS).await.unwrap();
    let ids: Vec<String> = c.cmp.changes.iter().map(|x| x.id.clone()).collect();
    let p = build_plan(&mut conn, project, &c, &ids, &PlanOptions::default()).await.unwrap();
    assert!(!p.steps.is_empty());
    (conn, c, p)
}

#[tokio::test]
async fn a_refused_apply_opens_no_second_connection() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["test", "prod"], |ds| ds.read_only = ds.id == "test");
    let project = Project::open(s.root()).unwrap();
    let o = PlanOptions::default();
    let doors = |env: &str, open: bool| pg.psql("postgres", &format!("ALTER DATABASE {env} ALLOW_CONNECTIONS {open}")).unwrap();
    for (env, confirm, why) in [("test", "test", "read-only"), ("prod", "dev", "Protected environment")] {
        let (conn, c, p) = planned(&s, &project, env).await;
        // Whoever tries to connect from now on gets another error.
        doors(env, false);
        let e = run_apply(&conn, &project, &c, &p, &o, Some(confirm)).await.unwrap_err();
        assert!(e.contains(why), "{env}: {e}");
        if env == "prod" {
            let e = run_apply(&conn, &project, &c, &p, &o, Some("prod")).await.unwrap_err();
            assert!(e.contains("not currently accepting connections"), "{e}");
        }
        doors(env, true);
        assert_eq!(pg.value(env, "SELECT count(*) FROM pg_tables WHERE schemaname IN ('public', 'store')"), "0", "{env}");
    }
}

#[tokio::test]
async fn the_writing_connection_closes_after_apply() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let project = Project::open(s.root()).unwrap();
    let open = || pg.value("postgres", "SELECT count(*) FROM pg_stat_activity WHERE application_name = 'open-schema'");
    let (conn, c, p) = planned(&s, &project, "dev").await;
    assert_eq!(open(), "1");
    let o = run_apply(&conn, &project, &c, &p, &PlanOptions::default(), None).await.unwrap();
    assert!(o.ok, "{o:?}");
    let start = std::time::Instant::now();
    while open() != "1" {
        assert!(start.elapsed().as_secs() < 10, "{} connections left", open());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    drop(conn);
}
