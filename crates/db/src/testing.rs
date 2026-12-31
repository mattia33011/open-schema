//! The tests every driver has to pass, on a real database: a database whose driver does not pass
//! them is not released.
//!
//! # A new driver
//!
//! 1. In its `Cargo.toml`, under `[dev-dependencies]`:
//!    `open-schema-db = { path = "../db", features = ["test-support"] }`, with `tokio` (`macros`, `rt`).
//! 2. In `tests/shared.rs`, implement [`Database`]: it starts the database, or creates the file, and
//!    says in its own SQL what the tests need.
//! 3. `open_schema_db::driver_tests!(start);`, where `start` is a function that returns
//!    `Option<impl Database>`: `None` skips the tests, where the database cannot run. It is called once
//!    per test, so each has its own database.
//!
//! `crates/pg/tests/shared.rs` is the example. What only one database has (privileges, enums, a rebuilt
//! table) is tested in its own crate.

use crate::apply::{execute, Outcome, Status};
use crate::driver::Driver;
use crate::flow::{build_plan, finish_sync, options, read_table, run_apply, run_compare, test_connection, Compared, Conn, Target};
use crate::secret::{Keyring, Secrets};
use open_schema_core::compare::sync::{sync_ops, SyncChoice};
use open_schema_core::compare::{prepare_db, Side};
use open_schema_core::datasource::{password_env_var, Datasource};
use open_schema_core::model::{Column, QName, Schema, Table};
use open_schema_core::ops::ModelOp;
use open_schema_core::plan::{Phase, Plan, PlanOptions, Step, Verification};
use open_schema_core::project::Project;
use open_schema_core::session::{Op, Session};
use std::path::Path;

/// A database to test a driver on. What it does here does not go through the driver.
pub trait Database {
    fn driver(&self) -> &'static dyn Driver;

    /// Creates an empty database and says how to reach it. Without `keyring`.
    fn create(&self, name: &str) -> Datasource;

    /// The right password, for the databases that ask for one: then they have to require it.
    fn password(&self) -> Option<&str>;

    /// Runs statements, and panics if one fails.
    fn run(&self, ds: &Datasource, sql: &str);

    /// The schema of [`Database::files`]; empty where there are no schemas.
    fn namespace(&self) -> &str;

    /// A name as it is written in SQL.
    fn quote(&self, name: &str) -> String;

    /// A small Project, as `(path, SQL)`: a table `parent` (`id`, primary key; `note`, a text that may
    /// be null), a table `child` with a foreign key to it, and whatever is worth reading back
    /// (defaults, checks, indexes, views), in expressions the database gives back as they are written:
    /// PostgreSQL makes `price >= 0` a `price >= 0::numeric`, a difference until the first alignment.
    fn files(&self) -> &[(&str, &str)];

    /// A condition on the rows of `parent` that tries to write to it, after creating in `ds` what it
    /// needs; `None` if the database has no such thing.
    fn writing_condition(&self, ds: &Datasource) -> Option<String>;

    /// The data type of a text without limits.
    fn text(&self) -> &str;

    /// Whether tables have comments.
    fn comments(&self) -> bool;

    /// Whether an error in a transaction undoes the DDL before it.
    fn ddl_rolls_back(&self) -> bool;
}

/// Declares one test for each function of this module. `start`: see the module.
#[macro_export]
macro_rules! driver_tests {
    ($start:path) => {
        $crate::driver_tests! { $start:
            importing_and_comparing_again_gives_no_differences
            an_applied_change_is_gone_from_the_next_compare
            the_reading_connection_refuses_every_write
            guards_stop_apply_before_any_statement
            an_error_half_way_leaves_what_the_database_declares
            a_failed_verification_stops_the_commit
            hostile_names_stay_data
            credentials_never_appear_in_messages
        }
    };
    ($start:path: $($test:ident)+) => {
        $(#[tokio::test]
        async fn $test() {
            let Some(db) = $start() else { return };
            $crate::testing::$test(&db).await;
        })+
    };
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

/// A Project and one database.
struct Case<'a, D: Database> {
    db: &'a D,
    dir: tempfile::TempDir,
    target: Target,
    password: Option<String>,
}

impl<'a, D: Database> Case<'a, D> {
    /// With the files of [`Database::files`] in the Project, or none.
    fn new(db: &'a D, name: &str, files: bool) -> Self {
        Self::on(db, db.create(name), files)
    }

    /// The same, on a database that is already there.
    fn on(db: &'a D, ds: Datasource, files: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Project::create_for(ds.dialect, dir.path(), "shared").unwrap();
        for (path, sql) in db.files().iter().filter(|_| files) {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, sql).unwrap();
        }
        let c = Case { db, dir, target: Target { ds, env: None, protected: false }, password: db.password().map(String::from) };
        assert!(!files || c.project().schema.tables.len() == 2, "{:?}", c.project().issues);
        c
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn project(&self) -> Project {
        Project::open(self.root()).unwrap()
    }

    fn table(&self, name: &str) -> QName {
        QName::new(self.db.namespace(), name)
    }

    /// The name of a table as SQL writes it.
    fn sql(&self, name: &str) -> String {
        match self.db.namespace() {
            "" => self.db.quote(name),
            n => format!("{}.{}", self.db.quote(n), self.db.quote(name)),
        }
    }

    fn run(&self, sql: &str) {
        self.db.run(&self.target.ds, sql);
    }

    async fn with_secrets<T>(&self, f: impl AsyncFnOnce(&Secrets<'_>) -> T) -> T {
        let var = password_env_var(&self.target.ds.id);
        let password = self.password.clone();
        let env = |k: &str| password.clone().filter(|_| k == var);
        f(&Secrets { keyring: &NoKeyring, pgpass: None, env: &env }).await
    }

    async fn try_compare(&self) -> Result<(Conn, Compared), String> {
        self.with_secrets(async |s: &Secrets<'_>| run_compare(self.db.driver(), &self.project(), self.target.clone(), s).await).await
    }

    /// The database as the driver reads it.
    async fn schema(&self) -> Schema {
        let password = self.password.as_ref().map(crate::secret::Password::new);
        let mut reader = self.db.driver().read(&self.target.ds, password.as_ref()).await.unwrap();
        reader.schema(&self.target.ds, &[], true).await.unwrap().schema
    }

    async fn compare(&self) -> (Conn, Compared) {
        self.try_compare().await.unwrap()
    }

    async fn rows(&self, table: &str, filter: &str) -> Result<Vec<Vec<Option<String>>>, String> {
        self.with_secrets(async |s: &Secrets<'_>| read_table(self.db.driver(), &self.target.ds, s, &self.table(table), filter, 100).await).await.map(|r| r.rows)
    }

    /// The plan for everything the Project has and the database does not.
    async fn plan(&self) -> (Conn, Compared, Plan) {
        let (mut conn, c) = self.compare().await;
        let ids: Vec<String> = c.cmp.changes.iter().filter(|x| matches!(x.side, Side::Project | Side::TwoWay)).map(|x| x.id.clone()).collect();
        let p = build_plan(&mut conn, &self.project(), &c, &ids, &PlanOptions::default()).await.unwrap();
        assert!(!p.steps.is_empty() && p.excluded.is_empty(), "{p:?}");
        (conn, c, p)
    }

    async fn apply(&self) -> Outcome {
        let (conn, c, p) = self.plan().await;
        let o = run_apply(&conn, &self.project(), &c, &p, &PlanOptions::default(), None).await.unwrap();
        assert!(o.ok && o.warning.is_none(), "{o:?}");
        o
    }

    async fn assert_clean(&self) {
        let c = self.compare().await.1;
        assert!(c.cmp.changes.is_empty() && c.warnings.is_empty(), "{:?} {:?}", c.cmp.changes, c.warnings);
    }

    fn edit(&self, ops: Vec<ModelOp>) {
        let mut session = Session::new(self.project());
        session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
        let r = session.save().unwrap();
        assert!(r.conflicts.is_empty() && r.skipped.is_empty(), "{r:?}");
    }
}

pub async fn importing_and_comparing_again_gives_no_differences<D: Database>(db: &D) {
    let t = Case::new(db, "imported", false);
    for (_, sql) in db.files() {
        t.run(sql);
    }
    let (_, c) = t.compare().await;
    assert!(c.cmp.first && c.warnings.is_empty(), "{:?}", c.warnings);
    let choice = SyncChoice { import: c.cmp.changes.iter().map(|x| x.id.clone()).collect(), ..SyncChoice::default() };
    let project = t.project();
    let prepared = prepare_db(&c.db, &options(&project, &c.target).unwrap());
    let ops = sync_ops(&project.schema, &prepared, &c.cmp, &choice).unwrap();
    let mut session = Session::new(project);
    session.apply(ops.into_iter().map(Op::Model).collect(), None).unwrap();
    assert!(session.save().unwrap().conflicts.is_empty());
    finish_sync(&session.project, &c, &choice).unwrap();

    let schema = t.project().schema;
    assert_eq!((schema.tables.len(), schema.tables[&t.table("child")].foreign_keys.len()), (2, 1), "{schema:?}");
    t.assert_clean().await;
    // Nor from the first contact, without what the import remembers.
    std::fs::remove_dir_all(t.root().join(".open-schema")).unwrap();
    t.assert_clean().await;
    // Everything was read: the Project written by hand has nothing more.
    Case::on(db, t.target.ds.clone(), true).assert_clean().await;
}

pub async fn an_applied_change_is_gone_from_the_next_compare<D: Database>(db: &D) {
    let t = Case::new(db, "applied", true);
    t.apply().await;
    t.assert_clean().await;
    t.run(&format!("INSERT INTO {} ({}, {}) VALUES (1, 'kept')", t.sql("parent"), db.quote("id"), db.quote("note")));

    let column = Column { not_null_name: None, native_options: vec![], name: "extra".into(), data_type: db.text().into(), not_null: false, default: None, identity: None, generated: None, collation: None, comment: None, annotations: vec![] };
    t.edit(vec![
        ModelOp::RenameColumn { table: t.table("parent"), column: "note".into(), new_name: "remark".into() },
        ModelOp::AddColumn { table: t.table("parent"), column, position: None },
    ]);
    t.apply().await;
    t.assert_clean().await;
    // The rows stay: a rename is not a new column.
    assert_eq!(t.rows("parent", "").await.unwrap(), [[Some("1".to_string()), Some("kept".into()), None]]);

    t.edit(vec![ModelOp::DropColumn { table: t.table("parent"), column: "extra".into() }]);
    t.apply().await;
    t.assert_clean().await;
    assert_eq!(t.rows("parent", "").await.unwrap(), [[Some("1".to_string()), Some("kept".into())]]);
}

pub async fn the_reading_connection_refuses_every_write<D: Database>(db: &D) {
    let t = Case::new(db, "reading", true);
    for (_, sql) in db.files() {
        t.run(sql);
    }
    let (parent, id) = (t.sql("parent"), db.quote("id"));
    t.run(&format!("INSERT INTO {parent} ({id}) VALUES (1)"));
    let condition = db.writing_condition(&t.target.ds);
    let before = t.schema().await;
    assert_eq!(before.tables.len(), 2);

    let writes = [
        format!("INSERT INTO {parent} ({id}) VALUES (2)"),
        format!("UPDATE {parent} SET {id} = 3"),
        format!("DELETE FROM {parent}"),
        format!("CREATE TABLE {} ({id} int)", t.sql("nope")),
        format!("DROP TABLE {}", t.sql("child")),
        format!("SELECT count(*) FROM {parent}"),
    ];
    let password = db.password().map(crate::secret::Password::new);
    let mut reader = db.driver().read(&t.target.ds, password.as_ref()).await.unwrap();
    let results = reader.counts(&writes).await.unwrap();
    for (sql, r) in writes.iter().zip(&results[..5]) {
        assert!(r.is_err(), "{sql}: {r:?}");
    }
    // One that fails does not stop the others, and nothing was written.
    assert_eq!(results[5], Ok(1));

    let conditions = [condition, Some(format!("1 = 1); DELETE FROM {parent}; --")), Some(format!("1 = 1) OR (SELECT count(*) FROM (DELETE FROM {parent}) x) = 0 --"))];
    for c in conditions.into_iter().flatten() {
        let r = t.rows("parent", &c).await;
        assert!(r.is_err(), "{c}: {r:?}");
    }
    assert_eq!(t.rows("parent", &format!("{id} = 1 -- a comment")).await.unwrap().len(), 1);
    assert_eq!(t.rows("parent", "").await.unwrap().len(), 1);
    assert_eq!(t.schema().await, before);
}

pub async fn guards_stop_apply_before_any_statement<D: Database>(db: &D) {
    let mut t = Case::new(db, "guards", true);
    let o = PlanOptions::default();
    let (project, name) = (t.project(), t.compare().await.1.database);
    let refused = async |t: &Case<'_, D>, confirm: Option<&str>, why: &str| {
        let (conn, c, p) = t.plan().await;
        let e = run_apply(&conn, &project, &c, &p, &o, confirm).await.unwrap_err();
        assert!(e.contains(why), "{confirm:?}: {e}");
        assert!(t.compare().await.1.db.tables.is_empty(), "{confirm:?}: the database was written");
    };
    t.target.ds.read_only = true;
    refused(&t, Some(&name), "read-only").await;
    t.target.ds.read_only = false;
    t.target.protected = true;
    for confirm in [None, Some("other"), Some(&*name.to_uppercase()), Some("")] {
        refused(&t, confirm, "Protected environment").await;
    }

    // The database changed after the comparison.
    let (conn, c, p) = t.plan().await;
    t.run(&format!("CREATE TABLE {} ({} int)", t.sql("sneaky"), db.quote("id")));
    let e = run_apply(&conn, &project, &c, &p, &o, Some(&name)).await.unwrap_err();
    assert!(e.contains("build the plan again"), "{e}");
    let tables = t.compare().await.1.db.tables;
    assert_eq!(tables.keys().collect::<Vec<_>>(), [&t.table("sneaky")]);
}

pub async fn an_error_half_way_leaves_what_the_database_declares<D: Database>(db: &D) {
    let t = Case::new(db, "half", false);
    let step = |sql: String| Step { sql, item: None, destructive: false, note: None, phase: Phase::Inside, restores: false, impact: None };
    let create = |name: &str| step(format!("CREATE TABLE {} ({} int);", t.sql(name), db.quote("id")));
    let plan = Plan { steps: vec![create("before"), step(format!("DROP TABLE {};", t.sql("missing"))), create("after")], ..Plan::default() };
    let password = db.password().map(crate::secret::Password::new);
    let mut writer = db.driver().write(&t.target.ds, password.as_ref()).await.unwrap();
    let o = execute(&mut *writer, &t.target.ds, false, None, &plan, &PlanOptions::default()).await.unwrap();
    assert!(!o.ok && o.steps[1].error.is_some(), "{o:?}");
    let status: Vec<Status> = o.steps.iter().map(|s| s.status).collect();
    assert_eq!(status[1..], [Status::Failed, Status::Skipped]);
    let left = t.compare().await.1.db.tables;
    if db.ddl_rolls_back() {
        assert_eq!(status[0], Status::RolledBack);
        assert!(left.is_empty(), "{left:?}");
    } else {
        assert_eq!(left.keys().collect::<Vec<_>>(), [&t.table("before")]);
    }
    // The connection is not left inside the transaction.
    let again = Plan { steps: vec![create("later")], ..Plan::default() };
    assert!(execute(&mut *writer, &t.target.ds, false, None, &again, &PlanOptions::default()).await.unwrap().ok);
    assert!(t.compare().await.1.db.tables.contains_key(&t.table("later")));
}

pub async fn a_failed_verification_stops_the_commit<D: Database>(db: &D) {
    let t = Case::new(db, "verified", false);
    let step = |sql: String, phase: Phase, restores: bool| Step { sql, item: None, destructive: false, note: None, phase, restores, impact: None };
    let create = |name: &str, phase: Phase| step(format!("CREATE TABLE {} ({} int);", t.sql(name), db.quote("id")), phase, false);
    let rows = |name: &str| Verification { sql: format!("SELECT count(*) FROM {};", t.sql(name)), what: format!("{name} is empty"), message: "{n} rows".into() };
    let mut plan = Plan {
        steps: vec![
            create("state", Phase::Before),
            create("made", Phase::Inside),
            step(format!("INSERT INTO {} VALUES (1), (2);", t.sql("made")), Phase::Inside, false),
            create("later", Phase::After),
            step(format!("DROP TABLE {};", t.sql("state")), Phase::After, true),
        ],
        verifications: vec![rows("state"), rows("made"), rows("state")],
        ..Plan::default()
    };
    let password = db.password().map(crate::secret::Password::new);
    let mut writer = db.driver().write(&t.target.ds, password.as_ref()).await.unwrap();
    let o = execute(&mut *writer, &t.target.ds, false, None, &plan, &PlanOptions::default()).await.unwrap();
    assert!(!o.ok, "{o:?}");
    assert_eq!(o.verifications.iter().map(|v| (v.status, v.error.as_deref())).collect::<Vec<_>>(), [(Status::Ok, None), (Status::Failed, Some("2 rows")), (Status::Skipped, None)]);
    let undone = Status::RolledBack;
    assert_eq!(o.steps.iter().map(|s| s.status).collect::<Vec<_>>(), [Status::Ok, undone, undone, Status::Skipped, Status::Ok]);
    let left = t.compare().await.1.db.tables;
    assert_eq!(left.contains_key(&t.table("made")), !db.ddl_rolls_back(), "{left:?}");
    assert!(!left.contains_key(&t.table("state")) && !left.contains_key(&t.table("later")), "{left:?}");

    // The same plan, with nothing wrong.
    plan.steps.remove(2);
    plan.steps.iter_mut().for_each(|s| s.sql = s.sql.replace("made", "fine"));
    plan.verifications = vec![rows("fine")];
    let o = execute(&mut *writer, &t.target.ds, false, None, &plan, &PlanOptions::default()).await.unwrap();
    assert!(o.ok && o.verifications[0].status == Status::Ok, "{o:?}");
    let left = t.compare().await.1.db.tables;
    assert!(left.contains_key(&t.table("fine")) && left.contains_key(&t.table("later")) && !left.contains_key(&t.table("state")), "{left:?}");
}

pub async fn hostile_names_stay_data<D: Database>(db: &D) {
    let t = Case::new(db, "hostile", true);
    t.apply().await;
    t.run(&format!("CREATE TABLE {} ({} int)", t.sql("victim"), db.quote("id")));
    let evil = |c: &str| format!("{c}\"`]; DROP TABLE victim; --");
    let mut x = Table::new(t.table(&evil("x")));
    x.comment = db.comments().then(|| "it's'; DROP TABLE victim; --".into());
    x.columns.push(Column { not_null_name: None, native_options: vec![], name: evil("c"), data_type: db.text().into(), not_null: false, default: Some("'a''; DROP TABLE victim; --'".into()), identity: None, generated: None, collation: None, comment: None, annotations: vec![] });
    t.edit(vec![ModelOp::CreateTable { table: x }]);
    t.apply().await;

    let (_, c) = t.compare().await;
    let left: Vec<&str> = c.cmp.changes.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(left, [format!("table:{}", t.table("victim"))], "only the table made by hand is left to see");
    assert!(c.db.tables[&t.table(&evil("x"))].columns.iter().any(|x| x.name == evil("c")));
    assert_eq!(t.rows(&evil("x"), &format!("{} IS NULL", db.quote(&evil("c")))).await.unwrap().len(), 0);
}

pub async fn credentials_never_appear_in_messages<D: Database>(db: &D) {
    const WRONG: &str = "wr0ng-pw-abc";
    let Some(right) = db.password() else { return };
    let mut t = Case::new(db, "secret", false);
    t.compare().await;
    let mut errors = vec![];
    for wrong in [Some(WRONG), None] {
        t.password = wrong.map(String::from);
        errors.push(t.try_compare().await.err().unwrap());
        errors.push(t.with_secrets(async |s: &Secrets<'_>| test_connection(db.driver(), &t.target.ds, s).await).await.unwrap_err());
        let password = wrong.map(crate::secret::Password::new);
        errors.push(db.driver().write(&t.target.ds, password.as_ref()).await.err().unwrap());
    }
    for e in &errors {
        assert!(!e.is_empty() && !e.contains(right) && !e.contains(WRONG), "{e}");
    }
    // Even when a statement repeats it.
    let password = crate::secret::Password::new(right);
    let mut reader = db.driver().read(&t.target.ds, Some(&password)).await.unwrap();
    let e = reader.counts(&[format!("SELECT * FROM {}", db.quote(right))]).await.unwrap().remove(0).unwrap_err();
    assert!(!e.contains(right), "{e}");
}
