//! The Applica / Sync flow against real Postgres 18 (SPEC §5, milestone 5): dev → test → prod,
//! conflicts, first contact, impact notes and where passwords come from. What every database has to
//! do is in `shared.rs`.
//! Needs Docker; set OPEN_SCHEMA_SKIP_DOCKER=1 to skip where Docker is unavailable.

mod common;

use common::{Pg, Setup};
use open_schema_core::compare::sync::{sync_ops, SyncChoice};
use open_schema_core::compare::{prepare_db, Part, Side};
use open_schema_core::datasource::Datasources;
use open_schema_core::ddl::full_script;
use open_schema_core::model::QName;
use open_schema_core::ops::{ColumnUpdate, Edit, ModelOp};
use open_schema_core::plan::{Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use open_schema_db::apply::{Outcome, Status};
#[cfg(unix)]
use open_schema_db::flow::test_connection;
use open_schema_pg::driver::Postgres;
use open_schema_db::flow::{build_plan, by_env, finish_sync, options, run_apply, run_compare, Compared, Conn};
use open_schema_db::secret::{Keyring, Secrets};
use std::path::Path;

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

async fn compare_with(s: &Setup, env: &str, vars: &(dyn Fn(&str) -> Option<String> + Sync), pgpass: Option<&Path>) -> Result<(Conn, Compared), String> {
    let project = Project::open(s.root()).unwrap();
    let all = Datasources::load(&s.datasources()).unwrap();
    let target = by_env(&project, &all, env)?;
    run_compare(&Postgres, &project, target, &Secrets { keyring: &NoKeyring, pgpass: pgpass.map(Path::to_path_buf), env: vars }).await
}

async fn compare(s: &Setup, env: &str) -> (Conn, Compared) {
    compare_with(s, env, &|_| None, None).await.unwrap()
}

fn applicable(c: &Compared) -> Vec<String> {
    c.cmp.changes.iter().filter(|x| matches!(x.side, Side::Project | Side::TwoWay)).map(|x| x.id.clone()).collect()
}

async fn plan_of(s: &Setup, conn: &mut Conn, c: &Compared, ids: &[String]) -> Plan {
    build_plan(conn, &Project::open(s.root()).unwrap(), c, ids, &PlanOptions::default()).await.unwrap()
}

/// Compare, plan every Project-side item and apply it; the environment's own name confirms.
async fn align(s: &Setup, env: &str) -> (Plan, Outcome) {
    let (mut conn, c) = compare(s, env).await;
    let p = plan_of(s, &mut conn, &c, &applicable(&c)).await;
    let project = Project::open(s.root()).unwrap();
    let o = run_apply(&conn, &project, &c, &p, &PlanOptions::default(), Some(&c.database)).await.unwrap();
    assert!(o.ok, "{env}: {o:?}");
    (p, o)
}

async fn assert_clean(s: &Setup, env: &str) {
    let (_, c) = compare(s, env).await;
    let left: Vec<_> = c.cmp.changes.iter().map(|x| (&x.id, x.side, &x.project, &x.db)).collect();
    assert!(left.is_empty(), "{env}: {left:?}");
}

fn edit(s: &Setup, ops: Vec<ModelOp>) {
    let mut session = Session::new(Project::open(s.root()).unwrap());
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    let r = session.save().unwrap();
    assert!(r.conflicts.is_empty() && r.skipped.is_empty(), "{r:?}");
}

fn user() -> QName {
    QName::new("public", "user")
}

#[tokio::test]
async fn dev_test_prod_with_rename() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "test", "prod"], |_| {});
    for env in ["dev", "test", "prod"] {
        let (p, o) = align(&s, env).await;
        assert!(!p.steps.is_empty());
        assert_eq!(o.warning, None);
        pg.psql(env, "INSERT INTO public.\"user\" (email, full_name, tags) VALUES ('ada@example.com', 'Ada', '{vip}'), ('bob@example.com', 'Bob', '{}')").unwrap();
        assert_clean(&s, env).await;
        assert!(s.root().join(format!(".open-schema/baseline/{env}/meta.yaml")).is_file());
    }

    edit(&s, vec![ModelOp::RenameColumn { table: user(), column: "tags".into(), new_name: "labels".into() }]);
    for env in ["dev", "test", "prod"] {
        let (p, _) = align(&s, env).await;
        let sql: Vec<&str> = p.steps.iter().map(|x| x.sql.as_str()).collect();
        assert!(sql.iter().any(|x| x.contains("RENAME COLUMN")), "{env}: {sql:?}");
        assert!(sql.iter().all(|x| !x.contains("DROP COLUMN")), "{env}: {sql:?}");
        assert_eq!(pg.value(env, "SELECT string_agg(labels::text, ',' ORDER BY id) FROM public.\"user\""), "{vip},{}", "{env}");
        assert_clean(&s, env).await;
        let base = s.root().join(format!(".open-schema/baseline/{env}"));
        let stored = std::fs::read_to_string(base.join("db/schema/public/user.sql")).unwrap();
        assert!(stored.contains("labels") && !stored.contains("tags"), "{env}: {stored}");
    }
}

/// The datasource is edited to point at another, empty database: nothing there was "removed" (#28).
#[tokio::test]
async fn the_baseline_of_another_database_is_not_used() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    assert!(!compare(&s, "dev").await.1.cmp.first);

    pg.psql("postgres", "CREATE DATABASE other").unwrap();
    let point_at = |db: &str| {
        let mut all = Datasources::load(&s.datasources()).unwrap();
        all.datasources[0].database = db.into();
        all.save(&s.datasources()).unwrap();
    };
    point_at("other");
    let (_, c) = compare(&s, "dev").await;
    let removed: Vec<_> = c.cmp.changes.iter().filter(|x| x.side == Side::Db && x.db.is_none()).map(|x| &x.id).collect();
    assert!(c.cmp.first && c.meta.is_none(), "the old database's baseline was used; removed: {removed:#?}");
    // Only looking at the other database does not lose the baseline of the first.
    point_at("dev");
    assert!(!compare(&s, "dev").await.1.cmp.first);

    // Edited between the comparison and Applica, which reloads the datasource: the baseline is
    // still the one of the database that was changed.
    edit(&s, vec![ModelOp::RenameColumn { table: user(), column: "tags".into(), new_name: "labels".into() }]);
    let (mut conn, mut c) = compare(&s, "dev").await;
    let p = plan_of(&s, &mut conn, &c, &applicable(&c)).await;
    c.target.ds.database = "other".into();
    let o = run_apply(&conn, &Project::open(s.root()).unwrap(), &c, &p, &PlanOptions::default(), Some("dev")).await.unwrap();
    assert!(o.ok, "{o:?}");
    point_at("other");
    assert!(compare(&s, "dev").await.1.cmp.first);
    point_at("dev");
    assert_clean(&s, "dev").await;
}

/// The baseline cannot be saved after the commit: the outcome is still there, with a warning (#31).
#[tokio::test]
async fn an_error_after_the_commit_keeps_the_outcome() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    // A file sits where the folder should be; in real life a full disk, or missing permissions.
    std::fs::create_dir_all(s.root().join(".open-schema")).unwrap();
    std::fs::write(s.root().join(".open-schema/baseline"), "").unwrap();
    let (_, o) = align(&s, "dev").await;
    assert!(o.steps.iter().all(|x| x.status == Status::Ok), "{o:?}");
    assert!(o.warning.as_ref().is_some_and(|w| w.contains("the baseline was not updated")), "{:?}", o.warning);
    assert_ne!(pg.value("dev", "SELECT count(*) FROM pg_tables WHERE schemaname = 'store'"), "0");
}

#[tokio::test]
async fn conflicts_and_one_sided_changes() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    let update = |t: &str| ColumnUpdate { data_type: Some(t.into()), ..Default::default() };
    // Same column changed on both sides, differently.
    let address = QName::new("public", "address");
    edit(&s, vec![ModelOp::AlterColumn { table: address, column: "line1".into(), update: update("varchar(250)") }]);
    pg.psql("dev", "ALTER TABLE public.address ALTER COLUMN line1 TYPE varchar(300)").unwrap();
    // Database only.
    pg.psql("dev", "ALTER TABLE store.product ALTER COLUMN name SET DEFAULT 'n'").unwrap();
    // Project only.
    let category = QName::new("store", "category");
    edit(&s, vec![ModelOp::AlterColumn { table: category, column: "name".into(), update: ColumnUpdate { comment: Some(Edit::Set("Nome".into())), ..Default::default() } }]);

    let (_, c) = compare(&s, "dev").await;
    let side_of = |table: &str, col: &str| c.cmp.changes.iter().find(|x| x.key.name.name == table && x.key.part == Part::Column { name: col.into() }).map(|x| x.side);
    assert_eq!(side_of("address", "line1"), Some(Side::Conflict), "{:?}", c.cmp.changes);
    assert_eq!(side_of("product", "name"), Some(Side::Db));
    assert_eq!(side_of("category", "name"), Some(Side::Project));
    assert_eq!(c.cmp.changes.len(), 3, "{:?}", c.cmp.changes);
}

#[tokio::test]
async fn sync_imports_a_database_change() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    pg.psql("dev", "ALTER TABLE store.product ALTER COLUMN name SET DEFAULT 'n'; ALTER TABLE public.\"user\" ADD COLUMN nick text; CREATE INDEX user_nick_idx ON public.\"user\" (nick)").unwrap();

    let (_, c) = compare(&s, "dev").await;
    let import: Vec<String> = c.cmp.changes.iter().filter(|x| x.side == Side::Db).map(|x| x.id.clone()).collect();
    assert_eq!(import.len(), c.cmp.changes.len(), "{:?}", c.cmp.changes);
    assert!(import.len() >= 3, "{import:?}");
    let choice = SyncChoice { import, ..SyncChoice::default() };
    let project = Project::open(s.root()).unwrap();
    let prepared = prepare_db(&c.db, &options(&project, &c.target).unwrap());
    let ops = sync_ops(&project.schema, &prepared, &c.cmp, &choice).unwrap();
    let mut session = Session::new(project);
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    assert!(session.save().unwrap().conflicts.is_empty());
    finish_sync(&session.project, &c, &choice).unwrap();

    let reopened = Project::open(s.root()).unwrap();
    assert!(reopened.schema.tables[&user()].columns.iter().any(|x| x.name == "nick"));
    assert_clean(&s, "dev").await;
}

#[tokio::test]
async fn first_contact_on_an_existing_database() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let project = Project::open(s.root()).unwrap();
    pg.psql("dev", &full_script(&project.schema).unwrap().join("\n\n")).unwrap();
    let (_, c) = compare(&s, "dev").await;
    assert!(c.cmp.first);
    assert!(c.cmp.changes.iter().all(|x| x.side == Side::TwoWay));
    println!("first contact: {} changes", c.cmp.changes.len());
    for x in &c.cmp.changes {
        println!("--- {}\n  project: {}\n  db:      {}", x.id, x.project.as_deref().unwrap_or("(absent)").replace('\n', "\n           "), x.db.as_deref().unwrap_or("(absent)").replace('\n', "\n           "));
    }
}

#[tokio::test]
async fn destructive_steps_carry_impact_notes() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    let long = "x".repeat(100);
    pg.psql("dev", &format!("INSERT INTO public.\"user\" (email, full_name) VALUES ('a@example.com', '{long}'), ('b@example.com', '{long}'), ('c@example.com', 'short')")).unwrap();
    edit(
        &s,
        vec![
            ModelOp::DropColumn { table: user(), column: "tags".into() },
            ModelOp::AlterColumn { table: user(), column: "full_name".into(), update: ColumnUpdate { data_type: Some("varchar(50)".into()), ..Default::default() } },
        ],
    );
    let (mut conn, c) = compare(&s, "dev").await;
    let p = plan_of(&s, &mut conn, &c, &applicable(&c)).await;
    let note = |needle: &str| p.steps.iter().find(|x| x.sql.contains(needle)).unwrap_or_else(|| panic!("{needle}: {p:?}")).note.clone().unwrap_or_default();
    assert!(note("DROP COLUMN").contains("Deletes the data of 3 rows"), "{}", note("DROP COLUMN"));
    assert!(note("varchar(50)").contains("2 values longer than 50"), "{}", note("varchar(50)"));
    assert!(p.steps.iter().filter(|x| x.destructive).all(|x| x.note.is_some()));
    // Planning only reads.
    assert_eq!(pg.value("dev", "SELECT count(*) FROM information_schema.columns WHERE table_name = 'user' AND column_name = 'tags'"), "1");
}

#[cfg(unix)] // a pgpass file others can read is refused only where files have modes
#[tokio::test]
async fn credentials_never_leak() {
    const RIGHT: &str = "s3cr3t-xyz";
    const WRONG: &str = "wr0ng-pw-abc";
    let Some(pg) = Pg::start(Some(RIGHT)) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let dir = tempfile::tempdir().unwrap();
    let pgpass = dir.path().join("pgpass");
    let write = |text: String, mode: u32| {
        std::fs::write(&pgpass, text).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pgpass, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let line = |pw: &str| format!("127.0.0.1:{}:dev:postgres:{pw}\n", pg.port);
    let var = |pw: &'static str| move |k: &str| (k == "OPEN_SCHEMA_PASSWORD_DEV").then(|| pw.to_string());
    let none = |_: &str| None;

    // The right password, from a private pgpass file and from the environment variable.
    write(line(RIGHT), 0o600);
    compare_with(&s, "dev", &none, Some(&pgpass)).await.unwrap();
    compare_with(&s, "dev", &var(RIGHT), None).await.unwrap();
    let ds = pg.datasource("dev", "dev");
    let secrets = Secrets { keyring: &NoKeyring, pgpass: None, env: &var(RIGHT) };
    assert_eq!(test_connection(&Postgres, &ds, &secrets).await.unwrap().database, "dev");

    // Refused: wrong password, no password, a pgpass file others can read.
    write(line(WRONG), 0o600);
    let mut errors = vec![
        compare_with(&s, "dev", &var(WRONG), None).await.err().unwrap(),
        compare_with(&s, "dev", &none, Some(&pgpass)).await.err().unwrap(),
        compare_with(&s, "dev", &none, None).await.err().unwrap(),
    ];
    write(line(RIGHT), 0o644);
    errors.push(compare_with(&s, "dev", &none, Some(&pgpass)).await.err().unwrap());
    let wrong_env = Secrets { keyring: &NoKeyring, pgpass: None, env: &var(WRONG) };
    errors.push(test_connection(&Postgres, &ds, &wrong_env).await.unwrap_err());
    for e in &errors {
        assert!(e.contains("password") || e.contains("autenticazione"), "{e}");
        for pw in [RIGHT, WRONG] {
            assert!(!e.contains(pw) && !format!("{e:?}").contains(pw), "{e}");
        }
    }
    for s in [&wrong_env, &secrets] {
        let dbg = format!("{:?} {ds:?}", s.password(&ds));
        assert!(!dbg.contains(RIGHT) && !dbg.contains(WRONG), "{dbg}");
    }
}

/// Privileges given by hand are no difference, and a view that Apply creates again keeps them.
#[tokio::test]
async fn a_view_created_again_keeps_the_privileges_given_by_hand() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    assert!(!Project::open(s.root()).unwrap().config.manage_grants);
    align(&s, "dev").await;
    pg.psql("dev", "CREATE ROLE report; GRANT SELECT ON store.v_order_total TO report;").unwrap();
    assert_clean(&s, "dev").await;
    let file = s.root().join("schema/store/views/v_order_total.sql");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("AS total"));
    std::fs::write(&file, text.replacen("AS total", "AS total, count(*) AS n", 1)).unwrap();
    align(&s, "dev").await;
    assert_eq!(pg.value("dev", "SELECT count(*) FROM information_schema.columns WHERE table_name = 'v_order_total' AND column_name = 'n'"), "1");
    assert_eq!(pg.value("dev", "SELECT has_table_privilege('report', 'store.v_order_total', 'SELECT')"), "t");
    assert_clean(&s, "dev").await;
}

/// Options that the Project does not have (#165): the table stays a normal one through Apply, rename included.
#[tokio::test]
async fn a_table_with_options_stays_a_normal_one() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    pg.psql("dev", "ALTER TABLE public.\"user\" SET (fillfactor = 50)").unwrap();
    let (_, c) = compare(&s, "dev").await;
    assert!(c.cmp.changes.is_empty() && c.warnings.iter().any(|w| w.contains("public.user") && w.contains("fillfactor=50")), "{:?} {:?}", c.cmp.changes, c.warnings);

    edit(&s, vec![ModelOp::RenameColumn { table: user(), column: "tags".into(), new_name: "labels".into() }]);
    let (_, o) = align(&s, "dev").await;
    assert_eq!(o.warning, None);
    assert_clean(&s, "dev").await;
    let to = QName::new("public", "person");
    edit(&s, vec![ModelOp::RenameTable { table: user(), new_name: to }]);
    let (p, _) = align(&s, "dev").await;
    assert!(p.steps.iter().any(|x| x.sql.contains("RENAME TO")) && p.steps.iter().all(|x| !x.sql.contains("DROP TABLE")), "{:?}", p.steps);
    // The views keep the old name in the Project: they are flagged, not changed.
    let (_, c) = compare(&s, "dev").await;
    assert!(c.cmp.changes.iter().all(|x| x.id.starts_with("view:")), "{:?}", c.cmp.changes);
    assert_eq!(pg.value("dev", "SELECT reloptions::text FROM pg_class WHERE relname = 'person'"), "{fillfactor=50}");
}

/// A `serial` column is an integer with a sequence in the database (#172).
#[tokio::test]
async fn a_serial_column_is_not_a_difference() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev", "test"], |_| {});
    let file = s.root().join("schema/public/ticket.sql");
    let write = |id: &str, rest: &str| std::fs::write(&file, format!("CREATE TABLE public.ticket (\n  id {id},\n  n integer{rest}\n);\n")).unwrap();
    write("serial PRIMARY KEY", "");
    align(&s, "dev").await;
    assert_clean(&s, "dev").await;
    // At the first contact too, without a baseline.
    let baseline = s.root().join(".open-schema/baseline/dev");
    std::fs::remove_dir_all(&baseline).unwrap();
    let (_, c) = compare(&s, "dev").await;
    assert!(c.cmp.first && c.cmp.changes.iter().all(|x| !x.id.contains("ticket")) && c.warnings.is_empty(), "{:?} {:?}", c.cmp.changes, c.warnings);

    // Another integer, then no longer a serial, then a serial again over the rows that are there.
    pg.psql("dev", "INSERT INTO public.ticket (n) VALUES (1), (2)").unwrap();
    for id in ["bigserial PRIMARY KEY", "bigint PRIMARY KEY", "serial PRIMARY KEY"] {
        write(id, "");
        let (_, o) = align(&s, "dev").await;
        assert_eq!(o.warning, None, "{id}");
        let (_, c) = compare(&s, "dev").await;
        assert!(c.cmp.changes.iter().all(|x| x.maybe_same || (x.id.starts_with("sequence:") && x.project.is_none())), "{id}: {:?}", c.cmp.changes);
        assert!(c.warnings.is_empty(), "{id}: {:?}", c.warnings);
    }
    pg.psql("dev", "INSERT INTO public.ticket (n) VALUES (3)").unwrap();
    assert_eq!(pg.value("dev", "SELECT string_agg(id::text, ',' ORDER BY id) FROM public.ticket"), "1,2,3");

    // A sequence with options of its own is said, and stays.
    pg.psql("test", "CREATE TABLE public.ticket (id serial PRIMARY KEY, n integer); ALTER SEQUENCE public.ticket_id_seq INCREMENT BY 5").unwrap();
    let (_, c) = compare(&s, "test").await;
    assert!(c.cmp.changes.iter().all(|x| !x.id.contains("ticket")) && c.warnings.iter().any(|w| w.contains("public.ticket_id_seq")), "{:?} {:?}", c.cmp.changes, c.warnings);
}

/// The database names the type of the column in its own words: the Project's are run (#189).
#[tokio::test]
async fn what_compares_a_column_follows_its_new_type() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let write = |t: &str| {
        let types = "CREATE TYPE public.old AS ENUM ('a', 'b');\nCREATE TYPE public.new AS ENUM ('a', 'b', 'c');\n";
        std::fs::write(s.root().join("schema/public/kinds.sql"), types).unwrap();
        std::fs::write(s.root().join("schema/public/kind.sql"), format!("CREATE TABLE public.kind (\n  k {t} DEFAULT 'a',\n  n integer,\n  g boolean GENERATED ALWAYS AS (k = 'b') STORED,\n  CONSTRAINT not_b CHECK (k <> 'b')\n);\nCREATE INDEX kind_a ON public.kind (n) WHERE k = 'a';\n")).unwrap();
        std::fs::write(s.root().join("schema/public/v_kind.sql"), "CREATE VIEW public.v_kind AS SELECT n FROM public.kind WHERE k = 'a';\n").unwrap();
    };
    write("public.old");
    align(&s, "dev").await;
    pg.psql("dev", "INSERT INTO public.kind (n) VALUES (7)").unwrap();
    for t in ["public.new", "text", "public.old"] {
        write(t);
        align(&s, "dev").await;
        assert_clean(&s, "dev").await;
    }
    assert_eq!(pg.value("dev", "SELECT n FROM public.v_kind"), "7");
}

/// A file that cannot be read hides its tables: neither a compare nor a plan may take them as removed.
#[tokio::test]
async fn an_unreadable_file_stops_the_compare_and_the_plan() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    let (mut conn, c) = compare(&s, "dev").await;
    std::fs::write(s.root().join("schema/store/product.sql"), "<<<<<<< HEAD").unwrap();
    let e = compare_with(&s, "dev", &|_| None, None).await.err().unwrap();
    assert!(e.contains("schema/store/product.sql"), "{e}");
    let e = build_plan(&mut conn, &Project::open(s.root()).unwrap(), &c, &[], &PlanOptions::default()).await.unwrap_err();
    assert!(e.contains("schema/store/product.sql"), "{e}");
}

/// Imports everything the database has and the Project does not.
async fn sync_all(s: &Setup, env: &str) {
    let (_, c) = compare(s, env).await;
    let import = c.cmp.changes.iter().filter(|x| x.side != Side::Project && x.db.is_some()).map(|x| x.id.clone()).collect();
    let choice = SyncChoice { import, ..SyncChoice::default() };
    let project = Project::open(s.root()).unwrap();
    let prepared = prepare_db(&c.db, &options(&project, &c.target).unwrap());
    let ops = sync_ops(&project.schema, &prepared, &c.cmp, &choice).unwrap();
    let mut session = Session::new(project);
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    assert!(session.save().unwrap().conflicts.is_empty());
    finish_sync(&session.project, &c, &choice).unwrap();
}

/// PostgreSQL renames a column in the keys, checks, indexes and foreign keys too.
#[tokio::test]
async fn sync_of_renames_made_in_the_database_leaves_nothing() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    pg.psql(
        "dev",
        "CREATE SCHEMA \"a.b\"; CREATE TABLE public.a (id int PRIMARY KEY, x int CHECK (x > 0), g int GENERATED ALWAYS AS (x * 2) STORED);
        CREATE INDEX a_x ON public.a (x) WHERE x > 1; CREATE TABLE \"a.b\".b (id int PRIMARY KEY, z text, a_id int REFERENCES public.a)",
    )
    .unwrap();
    sync_all(&s, "dev").await;
    for sql in [
        "ALTER TABLE public.a RENAME id TO id2",
        "ALTER TABLE public.a RENAME x TO x2",
        "ALTER TABLE \"a.b\".b RENAME a_id TO a_id2",
        "ALTER TABLE \"a.b\".b RENAME TO c",
        "ALTER TABLE public.a RENAME TO a2; ALTER TABLE \"a.b\".c ADD COLUMN n int",
    ] {
        pg.psql("dev", sql).unwrap();
        sync_all(&s, "dev").await;
        let (_, c) = compare(&s, "dev").await;
        // The fixture's own objects are not in this database: the Project's.
        assert!(c.cmp.changes.iter().all(|x| x.side == Side::Project && x.db.is_none()), "{sql}: {:#?}", c.cmp.changes);
    }
}

/// Functions written on Windows, or with spaces at the end of a line, have them in their body.
#[tokio::test]
async fn sync_keeps_the_exact_text_of_bodies_and_strings() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    pg.psql(
        "dev",
        "CREATE FUNCTION public.f() RETURNS int LANGUAGE plpgsql AS $$\r\nBEGIN\r\n  RETURN 1;  \r\nEND\r\n$$;
        CREATE FUNCTION public.g() RETURNS text LANGUAGE sql AS $$  \nSELECT 'a  \nb';\t\n$$;
        CREATE TYPE public.odd AS ENUM ('a \nb', 'c'); CREATE VIEW public.w AS SELECT 'a \nb'::text AS x",
    )
    .unwrap();
    sync_all(&s, "dev").await;
    assert_clean(&s, "dev").await;
    // Back in a new database, they are the same.
    pg.psql("postgres", "CREATE DATABASE again").unwrap();
    pg.psql("again", &full_script(&Project::open(s.root()).unwrap().schema).unwrap().join("\n\n")).unwrap();
    let body = "SELECT string_agg(md5(prosrc), ',' ORDER BY proname) FROM pg_proc WHERE proname IN ('f', 'g')";
    assert_eq!(pg.value("again", body), pg.value("dev", body));
}

/// A view with triggers, a function with the name of a view or of a table: each keeps its own comments.
#[tokio::test]
async fn sync_of_objects_with_the_same_name_leaves_nothing() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    pg.psql(
        "dev",
        "CREATE VIEW store.w AS SELECT 1 AS a; COMMENT ON VIEW store.w IS 'v'; COMMENT ON COLUMN store.w.a IS 'c'; CREATE FUNCTION store.w() RETURNS int LANGUAGE sql AS 'SELECT 1';
        CREATE VIEW store.u AS SELECT 1 AS a; COMMENT ON COLUMN store.u.a IS 'c';
        CREATE FUNCTION store.trg() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END'; CREATE TRIGGER t INSTEAD OF INSERT ON store.u FOR EACH ROW EXECUTE FUNCTION store.trg();
        CREATE TABLE store.p (id int) PARTITION BY RANGE (id); CREATE INDEX p_i ON store.p (id); COMMENT ON TABLE store.p IS 'p'; CREATE FUNCTION store.p() RETURNS int LANGUAGE sql AS 'SELECT 1'",
    )
    .unwrap();
    sync_all(&s, "dev").await;
    assert_clean(&s, "dev").await;
    assert!(Project::open(s.root()).unwrap().save().unwrap().written.is_empty());
}

/// A table with lint errors is left out of Apply, whatever its name: `"a.b".t` and `public."x.y"` too.
#[tokio::test]
async fn lint_errors_block_tables_with_dots_in_their_names() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let sql = "CREATE TABLE \"a.b\".t (id int PRIMARY KEY, d datetime);\nCREATE TABLE public.\"x.y\" (id int PRIMARY KEY, d datetime);\n";
    std::fs::write(s.root().join("schema/dots.sql"), sql).unwrap();
    let (_, c) = compare(&s, "dev").await;
    let blocked: Vec<String> = c.cmp.changes.iter().filter(|x| x.blocked.is_some()).map(|x| x.key.name.to_string()).collect();
    assert_eq!(blocked, ["a.b.t", "public.x.y"]);
}

/// A file with a byte order mark says the same things as one without.
#[tokio::test]
async fn a_byte_order_mark_is_no_difference() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    align(&s, "dev").await;
    let mut files = vec![s.root().join("open-schema.yaml")];
    let mut dirs = vec![s.root().join("schema")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() { dirs.push(p) } else { files.push(p) }
        }
    }
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        std::fs::write(f, format!("\u{feff}{text}")).unwrap();
    }
    assert_clean(&s, "dev").await;
}

/// Apply creates the schema of a table by itself: the next compare does not take it as removed.
#[tokio::test]
async fn a_schema_the_project_does_not_create_stays() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    std::fs::write(s.root().join("schema/x.sql"), "CREATE TABLE ab.t (id int PRIMARY KEY, d text);\n").unwrap();
    align(&s, "dev").await;
    assert_clean(&s, "dev").await;
    edit(&s, vec![ModelOp::RenameTable { table: QName::new("ab", "t"), new_name: QName::new("ab", "u") }]);
    align(&s, "dev").await;
    assert_clean(&s, "dev").await;
}

/// Renames in a schema with a dot in its name keep the rows, the index and the foreign key.
#[tokio::test]
async fn renames_in_a_schema_with_a_dot() {
    let Some(pg) = Pg::start(None) else { return };
    let s = Setup::new(&pg, &["dev"], |_| {});
    let sql = "CREATE SCHEMA \"a.b\";\nCREATE TABLE \"a.b\".t (id int PRIMARY KEY, d text);\nCREATE INDEX t_d ON \"a.b\".t (d);\nCREATE TABLE \"a.b\".c (id int PRIMARY KEY, t_id int REFERENCES \"a.b\".t (id));\n";
    std::fs::write(s.root().join("schema/dots.sql"), sql).unwrap();
    align(&s, "dev").await;
    pg.psql("dev", "INSERT INTO \"a.b\".t VALUES (1, 'x'); INSERT INTO \"a.b\".c VALUES (1, 1)").unwrap();
    let u = QName::new("a.b", "u");
    let column = |column: &str, new_name: &str| ModelOp::RenameColumn { table: u.clone(), column: column.into(), new_name: new_name.into() };
    edit(&s, vec![ModelOp::RenameTable { table: QName::new("a.b", "t"), new_name: u.clone() }, column("id", "key"), column("d", "e")]);
    let (p, _) = align(&s, "dev").await;
    let sql: Vec<&str> = p.steps.iter().map(|s| s.sql.as_str()).collect();
    assert!(sql.contains(&"ALTER TABLE \"a.b\".t RENAME TO u;"), "{sql:?}");
    assert!(!sql.iter().any(|s| s.contains("DROP") || s.contains("CREATE TABLE")), "{sql:?}");
    assert_clean(&s, "dev").await;
    assert_eq!(pg.value("dev", "SELECT u.key || u.e || c.t_id FROM \"a.b\".u JOIN \"a.b\".c ON c.t_id = u.key"), "1x1");
}
