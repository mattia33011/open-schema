//! The steps every front end (app, CLI, MCP) runs the same way: find the datasource of an
//! environment, read the database, compare, plan, apply and keep the baseline (SPEC §5).

use crate::apply::{self, Outcome};
use crate::driver::{Driver, Reader, Stats, TableRows, TestReport, Writer};
use crate::secret::{Password, Secrets};
use open_schema_core::compare::baseline::{self, Meta, Source};
use open_schema_core::compare::sync::{base_after_apply, base_after_sync, follow_created_again, SyncChoice};
use open_schema_core::compare::{follow_serials, compare, prepare_db, prepare_project, Baseline, CompareOptions, Comparison};
use open_schema_core::datasource::{load_ignore, protected, Datasource, Datasources, SslMode, Targets};
use open_schema_core::git::parse_status;
use open_schema_core::model::{QName, Schema, Severity};
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_core::review::iso_utc;
use open_schema_core::session::Session;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Instant, SystemTime};

/// The connection that reads, with what is needed to open the one that writes.
pub struct Conn {
    driver: &'static dyn Driver,
    reader: Box<dyn Reader>,
    /// The datasource as it was when this connection opened: Apply writes there, even if it was
    /// edited since then.
    ds: Datasource,
    password: Option<Password>,
}

impl Conn {
    async fn open(driver: &'static dyn Driver, ds: &Datasource, secrets: &Secrets<'_>) -> Result<Conn, String> {
        let password = secrets.password(ds);
        Ok(Conn { driver, reader: driver.read(ds, password.as_ref()).await?, ds: ds.clone(), password })
    }
}

pub async fn test_connection(driver: &dyn Driver, ds: &Datasource, secrets: &Secrets<'_>) -> Result<TestReport, String> {
    driver.test(ds, secrets.password(ds).as_ref()).await
}

/// Usage statistics; an error for the databases that do not give them, never an empty list.
pub async fn stats(conn: &mut Conn, ds: &Datasource) -> Result<Stats, String> {
    let stats = conn.reader.stats(ds, &ds.scope).await?;
    stats.ok_or_else(|| open_schema_core::tr!("Le statistiche d'uso non sono disponibili per i database {}", "Usage statistics are not available for {} databases", ds.dialect))
}

/// A datasource with the Project environment it serves.
#[derive(Clone, Debug)]
pub struct Target {
    pub ds: Datasource,
    pub env: Option<String>,
    /// Applica needs the database name typed (protected environment, or no environment).
    pub protected: bool,
}

/// The datasource linked to environment `env` in `.open-schema/targets.yaml`.
pub fn by_env(project: &Project, all: &Datasources, env: &str) -> Result<Target, String> {
    let targets = Targets::load(&project.root)?;
    if !project.config.environments().iter().any(|e| e.name == env) {
        let names: Vec<String> = project.config.environments().into_iter().map(|e| e.name).collect();
        return Err(open_schema_core::tr!("Ambiente {env} non definito nel Progetto (ambienti: {})", "Environment {env} not defined in the Project (environments: {})", names.join(", ")));
    }
    let id = targets.0.get(env).ok_or_else(|| open_schema_core::tr!("Nessun datasource collegato all'ambiente {env}: collegalo dall'app o in .open-schema/targets.yaml", "No datasource connected to the environment {env}: connect it from the app or in .open-schema/targets.yaml"))?;
    by_id(project, all, id)
}

pub fn by_id(project: &Project, all: &Datasources, id: &str) -> Result<Target, String> {
    let ds = all.get(id).cloned().ok_or_else(|| open_schema_core::tr!("Datasource {id} non trovato in datasources.yaml", "Datasource {id} not found in datasources.yaml"))?;
    same_dialect(project, &ds)?;
    let targets = Targets::load(&project.root)?;
    Ok(Target { env: targets.env_of(id).map(String::from), protected: protected(&project.config, &targets, id), ds })
}

/// A Project works only with databases of its own dialect.
pub fn same_dialect(project: &Project, ds: &Datasource) -> Result<(), String> {
    let (theirs, ours) = (ds.dialect, project.config.dialect);
    if theirs == ours {
        return Ok(());
    }
    Err(open_schema_core::tr!("Il datasource {} è un database {}, il Progetto è per {}", "The datasource {} is a {} database, the Project is for {}", ds.id, theirs.label(), ours.label()))
}

/// Tables with lint errors: never applied.
fn lint_errors(project: &Project) -> BTreeSet<QName> {
    let by_file = |f: &str| project.schema.table_sources.iter().find(|(_, s)| s.as_str() == f).map(|(q, _)| q.clone());
    Session::new(project.clone())
        .issues()
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .flat_map(|i| match i.object.as_deref() {
            Some(o) => project.schema.named(o).cloned().collect::<Vec<_>>(),
            None => i.file.as_deref().and_then(by_file).into_iter().collect(),
        })
        .collect()
}

pub fn options<'a>(project: &Project, t: &'a Target) -> Result<CompareOptions<'a>, String> {
    let mut ignore = project.config.ignore.clone();
    ignore.extend(load_ignore(&project.root, &t.ds.id)?);
    Ok(CompareOptions { ds: &t.ds, manage_grants: project.config.manage_grants, ignore, lint_errors: lint_errors(project) })
}

/// Uncommitted changes to the Schema SQL, diagrams or settings (`git status`); empty outside Git.
pub fn uncommitted(root: &Path) -> Vec<String> {
    let mut cmd = std::process::Command::new("git");
    for v in crate::secret::secret_vars() {
        cmd.env_remove(v);
    }
    let out = cmd.arg("-C").arg(root).args(["status", "--porcelain=v2", "-z", "--", "schema", "diagrams", "open-schema.yaml"]).output();
    match out {
        // A name that is not UTF-8 is still listed.
        Ok(o) if o.status.success() => parse_status(String::from_utf8_lossy(&o.stdout).as_bytes()).map(|s| s.entries.into_iter().map(|e| e.path).collect()).unwrap_or_default(),
        _ => vec![],
    }
}

/// One compare: the database read, the comparison and what the screens need around it.
pub struct Compared {
    pub target: Target,
    pub version: String,
    pub database: String,
    /// The database as read (not prepared).
    pub db: Schema,
    pub base: Option<Baseline>,
    pub meta: Option<Meta>,
    /// The database that was read: `target` may be reloaded before Applica, this may not.
    pub source: Source,
    pub cmp: Comparison,
    /// SSL on a protected environment, objects that could not be read, uncommitted changes.
    pub warnings: Vec<String>,
    /// See [`crate::driver::ReadSchema::commented`].
    pub commented: Vec<(QName, u32)>,
    pub ms: u32,
}

/// A schema Sync can read: tables in the database and in the Project (a schema only in the Project is a removal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaInfo {
    pub name: String,
    pub db_tables: u32,
    pub project_tables: u32,
}

/// Connects and lists only the schemas (READ ONLY): the first step of Sync, before the real read.
pub async fn list_schemas(driver: &'static dyn Driver, project: &Project, target: &Target, secrets: &Secrets<'_>) -> Result<Vec<SchemaInfo>, String> {
    let mut conn = Conn::open(driver, &target.ds, secrets).await?;
    let Some(names) = conn.reader.schemas().await? else { return Ok(vec![]) };
    let mut out: std::collections::BTreeMap<String, SchemaInfo> = names.into_iter().map(|(name, n)| (name.clone(), SchemaInfo { name, db_tables: n, project_tables: 0 })).collect();
    for q in project.schema.tables.keys() {
        out.entry(q.schema.clone()).or_insert_with(|| SchemaInfo { name: q.schema.clone(), db_tables: 0, project_tables: 0 }).project_tables += 1;
    }
    Ok(out.into_values().collect())
}

/// The most rows `read_table` returns.
pub const MAX_ROWS: u32 = 1000;

/// Reads up to `limit` rows of `table`, those matching the SQL condition `filter` (may be empty).
pub async fn read_table(driver: &'static dyn Driver, ds: &Datasource, secrets: &Secrets<'_>, table: &QName, filter: &str, limit: u32) -> Result<TableRows, String> {
    Conn::open(driver, ds, secrets).await?.reader.rows(table, filter, limit.clamp(1, MAX_ROWS)).await
}

/// A warning when a protected environment is reached without verified encryption.
fn ssl_warning(ds: &Datasource, protected: bool) -> Option<String> {
    (protected && ds.path.is_none() && matches!(ds.ssl, SslMode::Disable | SslMode::Prefer))
        .then(|| open_schema_core::tr!("Ambiente protetto con SSL «{}»: la connessione può non essere cifrata. Usa almeno «require».", "Protected environment with SSL “{}”: the connection may not be encrypted. Use at least “require”.", ssl_name(ds.ssl)))
}

fn ssl_name(m: SslMode) -> &'static str {
    match m {
        SslMode::Disable => "disable",
        SslMode::Prefer => "prefer",
        SslMode::Require => "require",
        SslMode::VerifyCa => "verify-ca",
        SslMode::VerifyFull => "verify-full",
    }
}

/// Privileges are always read: the compare hides them when the Project does not manage them, but a
/// view that Apply creates again has to get them back.
const GRANTS: bool = true;

/// Connects, reads the database (READ ONLY) and compares it with the Project.
pub async fn run_compare(driver: &'static dyn Driver, project: &Project, target: Target, secrets: &Secrets<'_>) -> Result<(Conn, Compared), String> {
    project.check_sql_files()?;
    let start = Instant::now();
    let mut conn = Conn::open(driver, &target.ds, secrets).await?;
    let read = conn.reader.schema(&target.ds, &target.ds.scope, GRANTS).await?;
    let commented = read.commented.clone();
    let server = conn.reader.server().clone();
    // The baseline of another database (the datasource was edited) would show its tables as removed.
    let stored = baseline::load(&project.root, &target.ds.id)?.filter(|(_, m)| m.is_of(&target.ds));
    let (mut base, meta) = match stored {
        Some((b, m)) => (Some(b), Some(m)),
        None => (None, None),
    };
    let (db, mut warnings) = read.following(&project.schema, base.as_ref());
    // One stored before `serial` was understood.
    if let Some(b) = &mut base {
        follow_serials(&project.schema, None, &mut b.db);
    }
    warnings.extend(ssl_warning(&target.ds, target.protected));
    let cmp = compare(&project.schema, &db, base.as_ref(), &options(project, &target)?)?;
    let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let c = Compared { version: server.version, database: server.database, source: Source::of(&target.ds), target, db, base, meta, cmp, warnings, commented, ms };
    Ok((conn, c))
}

/// After the Sync operations were applied to the Project: stores the new baseline.
pub fn finish_sync(project: &Project, c: &Compared, choice: &SyncChoice) -> Result<(), String> {
    let prepared = prepare_db(&c.db, &options(project, &c.target)?);
    let b = base_after_sync(c.base.clone(), &prepared, &c.cmp, choice);
    baseline::save(&project.root, &c.target.ds.id, &b, &Meta { synced_at: iso_utc(SystemTime::now()), server_version: c.version.clone(), source: Some(c.source.clone()) })
}

/// The plan for the chosen items, with impact checks run (READ ONLY).
pub async fn build_plan(conn: &mut Conn, project: &Project, c: &Compared, selected: &[String], o: &PlanOptions) -> Result<Plan, String> {
    // The files may have changed since the compare.
    project.check_sql_files()?;
    let mut p = plan(&project.schema, &c.db, &c.cmp, selected, o, &options(project, &c.target)?, Some(&c.version))?;
    for r in &mut p.rebuilds {
        r.comments = c.commented.iter().find(|(q, _)| *q == r.was).map_or(0, |(_, n)| *n);
    }
    apply::impacts(&mut *conn.reader, &mut p).await?;
    Ok(p)
}

/// Runs a plan after checking the database did not change since the compare, then reads the
/// database back and updates the baseline for the items fully applied. `Err` means nothing was run.
/// The connection that writes opens here, to the database `conn` read, and closes at the end.
pub async fn run_apply(conn: &Conn, project: &Project, c: &Compared, p: &Plan, o: &PlanOptions, confirm: Option<&str>) -> Result<Outcome, String> {
    // The guard runs first: a refused Apply does not even open the connection that writes.
    open_schema_core::datasource::check_apply(&c.target.ds, c.target.protected, &conn.reader.server().database, confirm)?;
    let mut writer = conn.driver.write(&conn.ds, conn.password.as_ref()).await?;
    let now = writer.schema(&c.target.ds, &c.target.ds.scope, GRANTS).await?;
    if now.following(&project.schema, c.base.as_ref()).0 != c.db {
        return Err(open_schema_core::lang::pick("Il database è cambiato dopo il confronto: ricalcola il piano", "The database changed after the comparison: build the plan again").into());
    }
    let mut out = apply::execute(&mut *writer, &c.target.ds, c.target.protected, confirm, p, o).await?;
    let ids = apply::applied_items(&out, p);
    // The database has changed: from here on a failure is a warning, never the loss of the outcome.
    if !ids.is_empty()
        && let Err(e) = baseline_after_apply(&mut *writer, project, c, p, &ids).await
    {
        out.warning = Some(open_schema_core::tr!("Le modifiche sono nel database, ma la baseline non è stata aggiornata: {e}", "The changes are in the database, but the baseline was not updated: {e}"));
    }
    Ok(out)
}

/// Reads the database back and stores the baseline of the applied items.
async fn baseline_after_apply(writer: &mut dyn Writer, project: &Project, c: &Compared, p: &Plan, ids: &[String]) -> Result<(), String> {
    let after = writer.schema(&c.target.ds, &c.target.ds.scope, GRANTS).await?;
    let (after, _) = after.following(&project.schema, c.base.as_ref());
    let co = options(project, &c.target)?;
    let applied: Vec<_> = c.cmp.changes.iter().filter(|ch| ids.contains(&ch.id)).collect();
    let (mine, after) = (prepare_project(&project.schema, &co), prepare_db(&after, &co));
    let mut b = base_after_apply(c.base.clone(), &mine, &after, &c.cmp, &applied);
    let ran: Vec<&str> = p.steps.iter().filter(|s| s.item.as_ref().is_some_and(|i| ids.contains(i))).map(|s| s.sql.as_str()).collect();
    follow_created_again(&mut b, &mine, &after, &c.cmp, &ran);
    baseline::save(&project.root, &c.target.ds.id, &b, &Meta { synced_at: iso_utc(SystemTime::now()), server_version: c.version.clone(), source: Some(c.source.clone()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Answer, ReadSchema, Server};

    /// A database without schemas and statistics: only what is mandatory.
    struct Plain(Server);

    impl Driver for Plain {
        fn read<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Reader>> {
            Box::pin(async { Ok(Box::new(Plain(self.0.clone())) as Box<dyn Reader>) })
        }
        fn write<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Writer>> {
            Box::pin(async { Err("no".into()) })
        }
        fn test<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, TestReport> {
            Box::pin(async { Err("no".into()) })
        }
    }

    impl Reader for Plain {
        fn server(&self) -> &Server {
            &self.0
        }
        fn schema<'a>(&'a mut self, _: &'a Datasource, _: &'a [String], _: bool) -> Answer<'a, ReadSchema> {
            Box::pin(async { Ok(ReadSchema { schema: Schema::default(), plain: vec![], warnings: vec![], commented: vec![] }) })
        }
        fn rows<'a>(&'a mut self, _: &'a QName, filter: &'a str, limit: u32) -> Answer<'a, TableRows> {
            Box::pin(async move { Ok(TableRows { columns: vec![filter.into()], rows: vec![vec![Some(limit.to_string())]] }) })
        }
        fn counts<'a>(&'a mut self, _: &'a [String]) -> Answer<'a, Vec<Result<i64, String>>> {
            Box::pin(async { Ok(vec![]) })
        }
    }

    #[tokio::test]
    async fn what_a_database_does_not_have_is_said() {
        let driver: &'static dyn Driver = Box::leak(Box::new(Plain(Server { version: "3".into(), database: "f".into() })));
        let mut ds = crate::secret::sample("x");
        ds.dialect = open_schema_core::dialect::Dialect::Sqlite;
        ds.keyring = false;
        let secrets = Secrets { keyring: &crate::secret::OsKeyring, pgpass: None, env: &|_| None };
        let mut conn = Conn::open(driver, &ds, &secrets).await.unwrap();
        assert_eq!(stats(&mut conn, &ds).await.unwrap_err(), "Usage statistics are not available for sqlite databases");

        let dir = tempfile::tempdir().unwrap();
        let project = Project::create(dir.path(), "x").unwrap();
        let target = Target { ds: ds.clone(), env: None, protected: true };
        assert_eq!(list_schemas(driver, &project, &target, &secrets).await.unwrap(), []);
        // The limit on the rows does not depend on the driver.
        let rows = read_table(driver, &ds, &secrets, &QName::new("a", "b"), "c", 1_000_000).await.unwrap().rows;
        assert_eq!(rows, [[Some(MAX_ROWS.to_string())]]);
    }

    #[test]
    fn a_datasource_of_another_dialect_is_refused() {
        use open_schema_core::dialect::Dialect;
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::create(dir.path(), "x").unwrap();
        let all = Datasources { datasources: vec![crate::secret::sample("x")] };
        let mut t = Targets::default();
        t.set("dev", Some("x"));
        t.save(dir.path()).unwrap();
        assert_eq!(by_env(&project, &all, "dev").unwrap().ds.id, "x");
        project.config.dialect = Dialect::Sqlite;
        for e in [by_env(&project, &all, "dev"), by_id(&project, &all, "x")] {
            assert_eq!(e.unwrap_err(), "The datasource x is a PostgreSQL database, the Project is for SQLite");
        }
    }

    #[tokio::test]
    async fn a_schema_that_changed_after_the_compare_stops_apply() {
        use crate::fake::{Fake, State};
        use open_schema_core::sql::{assemble, parse_file};
        let schema = |sql: &str| assemble(vec![("schema/db.sql".into(), parse_file(sql).unwrap().0)]).0;
        let fake: &'static Fake = Box::leak(Box::new(Fake::new(State::default())));
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::create(dir.path(), "x").unwrap();
        project.schema = schema("CREATE TABLE public.t (a int);");
        let secrets = Secrets { keyring: &crate::secret::OsKeyring, pgpass: None, env: &|_| None };
        let mut ds = crate::secret::sample("x");
        ds.keyring = false;
        let target = Target { ds, env: None, protected: false };
        let (mut conn, c) = run_compare(fake, &project, target, &secrets).await.unwrap();
        let ids: Vec<String> = c.cmp.changes.iter().map(|x| x.id.clone()).collect();
        let o = PlanOptions::default();
        let mut p = build_plan(&mut conn, &project, &c, &ids, &o).await.unwrap();
        assert!(!p.steps.is_empty() && p.verifications.is_empty() && !p.backup);
        p.backup = true;

        fake.state.lock().unwrap().schema = schema("CREATE TABLE public.other (a int);");
        let e = run_apply(&conn, &project, &c, &p, &o, None).await.unwrap_err();
        assert!(e.contains("build the plan again") && fake.log().is_empty(), "{e} {:?}", fake.log());
        // As it was, Apply runs.
        fake.state.lock().unwrap().schema = Schema::default();
        assert!(run_apply(&conn, &project, &c, &p, &o, None).await.unwrap().ok);
        assert_eq!(fake.log()[..2], ["BACKUP", "BEGIN"]);
    }

    #[test]
    fn protected_environments_warn_below_require() {
        let mut d = crate::secret::sample("x");
        for (m, warn) in [(SslMode::Disable, true), (SslMode::Prefer, true), (SslMode::Require, false), (SslMode::VerifyFull, false)] {
            d.ssl = m;
            assert_eq!(ssl_warning(&d, true).is_some(), warn, "{m:?}");
            assert!(ssl_warning(&d, false).is_none());
            assert!(ssl_warning(&Datasource { path: Some("/a.db".into()), ..d.clone() }, true).is_none());
        }
    }
}
