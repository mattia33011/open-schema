//! The steps every front end (app, CLI, MCP) runs the same way: find the datasource of an
//! environment, read the database, compare, plan, apply and keep the baseline (SPEC §5).

use crate::apply::{self, Outcome};
use crate::connect::{connect, ssl_warning, Reader, Writer};
use crate::introspect::{introspect, read_schema, schema_names};
use open_schema_core::compare::baseline::{self, Meta, Source};
use open_schema_core::compare::sync::{base_after_apply, base_after_sync, SyncChoice};
use open_schema_core::compare::{compare, prepare_db, prepare_project, Baseline, CompareOptions, Comparison};
use open_schema_core::datasource::{load_ignore, protected, Datasource, Datasources, Targets};
use open_schema_db::secret::Secrets;
use open_schema_core::model::{QName, Schema, Severity};
use open_schema_core::plan::{plan, Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_core::review::iso_utc;
use open_schema_core::session::Session;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Instant, SystemTime};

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
    let targets = Targets::load(&project.root)?;
    Ok(Target { env: targets.env_of(id).map(String::from), protected: protected(&project.config, &targets, id), ds })
}

/// Tables with lint errors: never applied.
fn lint_errors(project: &Project) -> BTreeSet<QName> {
    let by_file = |f: &str| project.schema.table_sources.iter().find(|(_, s)| s.as_str() == f).map(|(q, _)| q.clone());
    Session::new(project.clone())
        .issues()
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .filter_map(|i| {
            let from_object = i.object.as_deref().and_then(|o| {
                let mut it = o.splitn(3, '.');
                Some(QName::new(it.next()?, it.next()?))
            });
            from_object.or_else(|| i.file.as_deref().and_then(by_file))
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
    for v in open_schema_db::secret::secret_vars() {
        cmd.env_remove(v);
    }
    let out = cmd.arg("-C").arg(root).args(["status", "--porcelain", "--", "schema", "diagrams", "open-schema.yaml"]).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).lines().map(|l| l.get(3..).unwrap_or(l).to_string()).collect(),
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
pub async fn list_schemas(project: &Project, target: &Target, secrets: &Secrets<'_>) -> Result<Vec<SchemaInfo>, String> {
    let mut conn = connect(&target.ds, secrets).await?;
    let mut out: std::collections::BTreeMap<String, SchemaInfo> = schema_names(&mut conn).await?.into_iter().map(|(name, n)| (name.clone(), SchemaInfo { name, db_tables: n, project_tables: 0 })).collect();
    for q in project.schema.tables.keys() {
        out.entry(q.schema.clone()).or_insert_with(|| SchemaInfo { name: q.schema.clone(), db_tables: 0, project_tables: 0 }).project_tables += 1;
    }
    Ok(out.into_values().collect())
}

/// Rows of one table, every value as text (`None` = NULL).
#[derive(Clone, Debug, PartialEq)]
pub struct TableRows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

/// The most rows `read_table` returns.
pub const MAX_ROWS: u32 = 1000;

/// Reads up to `limit` rows of `table`, those matching the SQL condition `filter` (may be empty).
/// READ ONLY transaction, one statement, 15 s limit: a condition cannot change anything.
pub async fn read_table(ds: &Datasource, secrets: &Secrets<'_>, table: &QName, filter: &str, limit: u32) -> Result<TableRows, String> {
    let mut conn = connect(ds, secrets).await?;
    let tx = conn.read_only().await?;
    tx.batch_execute("SET LOCAL statement_timeout = '15s'").await.map_err(|e| e.to_string())?;
    let name = open_schema_core::sql::pg::quote_qname(table);
    let cols = tx
        .query("SELECT attname::text FROM pg_attribute WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped ORDER BY attnum", &[&name])
        .await
        .map_err(|e| e.as_db_error().map_or_else(|| e.to_string(), |d| d.message().to_string()))?;
    let columns: Vec<String> = cols.iter().map(|r| r.get(0)).collect();
    if columns.is_empty() {
        return Err(open_schema_core::tr!("{table} non ha colonne leggibili", "{table} has no readable columns"));
    }
    let list = columns.iter().map(|c| format!("{}::text", open_schema_core::sql::pg::quote_ident(c))).collect::<Vec<_>>().join(", ");
    let filter = filter.trim();
    // The newline keeps a trailing `--` comment in the condition from swallowing the parenthesis.
    let wher = if filter.is_empty() { String::new() } else { format!(" WHERE ({filter}\n)") };
    let sql = format!("SELECT {list} FROM {name}{wher} LIMIT {}", limit.clamp(1, MAX_ROWS));
    let rows = tx.query(&sql, &[]).await.map_err(|e| e.as_db_error().map_or_else(|| e.to_string(), |d| d.message().to_string()))?;
    let rows = rows.iter().map(|r| (0..columns.len()).map(|i| r.get::<_, Option<String>>(i)).collect()).collect();
    Ok(TableRows { columns, rows })
}

/// Privileges are always read: the compare hides them when the Project does not manage them, but a
/// view that Apply creates again has to get them back.
const GRANTS: bool = true;

/// Connects, reads the database (READ ONLY) and compares it with the Project.
pub async fn run_compare(project: &Project, target: Target, secrets: &Secrets<'_>) -> Result<(Reader, Compared), String> {
    let start = Instant::now();
    let mut conn = connect(&target.ds, secrets).await?;
    let (db, mut warnings) = introspect(&mut conn, &target.ds, GRANTS).await?;
    warnings.extend(ssl_warning(&target.ds, target.protected));
    // The baseline of another database (the datasource was edited) would show its tables as removed.
    let stored = baseline::load(&project.root, &target.ds.id)?.filter(|(_, m)| m.is_of(&target.ds));
    let (base, meta) = match stored {
        Some((b, m)) => (Some(b), Some(m)),
        None => (None, None),
    };
    let cmp = compare(&project.schema, &db, base.as_ref(), &options(project, &target)?);
    let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let c = Compared { version: conn.version.clone(), database: conn.database.clone(), source: Source::of(&target.ds), target, db, base, meta, cmp, warnings, ms };
    Ok((conn, c))
}

/// After the Sync operations were applied to the Project: stores the new baseline.
pub fn finish_sync(project: &Project, c: &Compared, choice: &SyncChoice) -> Result<(), String> {
    let prepared = prepare_db(&c.db, &options(project, &c.target)?);
    let b = base_after_sync(c.base.clone(), &prepared, &c.cmp, choice);
    baseline::save(&project.root, &c.target.ds.id, &b, &Meta { synced_at: iso_utc(SystemTime::now()), server_version: c.version.clone(), source: Some(c.source.clone()) })
}

/// The plan for the chosen items, with impact checks run (READ ONLY).
pub async fn build_plan(conn: &mut Reader, project: &Project, c: &Compared, selected: &[String], o: &PlanOptions) -> Result<Plan, String> {
    let mut p = plan(&project.schema, &c.db, &c.cmp, selected, o, &options(project, &c.target)?);
    apply::impacts(conn, &mut p).await?;
    Ok(p)
}

/// Runs a plan after checking the database did not change since the compare, then reads the
/// database back and updates the baseline for the items fully applied. `Err` means nothing was run.
/// The connection that writes opens here, to the database `conn` read, and closes at the end.
pub async fn run_apply(conn: &Reader, project: &Project, c: &Compared, p: &Plan, o: &PlanOptions, confirm: Option<&str>) -> Result<Outcome, String> {
    // The guard runs first: a refused Apply does not even open the connection that writes.
    open_schema_core::datasource::check_apply(&c.target.ds, c.target.protected, &conn.database, confirm)?;
    let mut writer = conn.writer().await?;
    let (now, _) = read_schema(&mut writer.link, &c.target.ds, GRANTS).await?;
    if now != c.db {
        return Err(open_schema_core::lang::pick("Il database è cambiato dopo il confronto: ricalcola il piano", "The database changed after the comparison: build the plan again").into());
    }
    let mut out = apply::execute(&mut writer, &c.target.ds, c.target.protected, confirm, p, o).await?;
    let ids = apply::applied_items(&out);
    // The database has changed: from here on a failure is a warning, never the loss of the outcome.
    if !ids.is_empty()
        && let Err(e) = baseline_after_apply(&mut writer, project, c, &ids).await
    {
        out.warning = Some(open_schema_core::tr!("Le modifiche sono nel database, ma la baseline non è stata aggiornata: {e}", "The changes are in the database, but the baseline was not updated: {e}"));
    }
    Ok(out)
}

/// Reads the database back and stores the baseline of the applied items.
async fn baseline_after_apply(writer: &mut Writer, project: &Project, c: &Compared, ids: &[String]) -> Result<(), String> {
    let (after, _) = read_schema(&mut writer.link, &c.target.ds, GRANTS).await?;
    let co = options(project, &c.target)?;
    let applied: Vec<_> = c.cmp.changes.iter().filter(|ch| ids.contains(&ch.id)).collect();
    let b = base_after_apply(c.base.clone(), &prepare_project(&project.schema, &co), &prepare_db(&after, &co), &c.cmp, &applied);
    baseline::save(&project.root, &c.target.ds.id, &b, &Meta { synced_at: iso_utc(SystemTime::now()), server_version: c.version.clone(), source: Some(c.source.clone()) })
}
