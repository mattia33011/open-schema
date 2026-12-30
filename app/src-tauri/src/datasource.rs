//! Datasources in the app (SPEC §5): configuration, test connection, Sync, Applica. The UI never
//! sees a password after it is typed, never sends SQL to run: Applica runs the plan the core built
//! and kept here.

use crate::{report_conflicts, schedule_autosave, with_session, AppState, Res};
use open_schema_core::compare::baseline::{self, Meta};
use open_schema_core::compare::sync::{sync_ops, SyncChoice};
use open_schema_core::compare::{prepare_db, Change};
use open_schema_core::datasource::{add_ignore, datasources_path, edit_environments, EnvEdit, password_env_var, protected, remove_ignore, rename_ignore, Datasource, Datasources, Targets};
use open_schema_core::plan::{script, Plan, PlanOptions};
use open_schema_core::project::Project;
use open_schema_core::session::{ApplyResult, Op};
use open_schema_db::apply::{log, Outcome};
use open_schema_db::driver::TestReport;
use open_schema_db::flow::{read_table, build_plan, by_id, finish_sync, list_schemas, options, run_apply, run_compare, same_dialect, test_connection, uncommitted, Compared, Conn};
use open_schema_drivers::driver;
use open_schema_db::secret::{pgpass_path, Keyring, OsKeyring, Secrets};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tauri::{AppHandle, State};

/// The last compare, kept with the connection that read it until Sync or Applica uses it.
pub struct Current {
    conn: Conn,
    compared: Compared,
    plan: Option<Planned>,
}

/// The plan the user is looking at: run only with its token, against the Project it was built from.
struct Planned {
    plan: Plan,
    options: PlanOptions,
    project: Project,
    token: u64,
}

static TOKENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub type Pending = tokio::sync::Mutex<Option<Current>>;

fn vars(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

fn ds_path() -> Res<PathBuf> {
    datasources_path(&vars).ok_or_else(|| open_schema_core::lang::pick("Cartella di configurazione dell'utente non trovata", "User configuration folder not found").to_string())
}

fn root(state: &AppState) -> Res<PathBuf> {
    with_session(state, |s| Ok(s.project.root.clone()))
}

#[derive(Serialize)]
pub struct EnvView {
    name: String,
    color: Option<String>,
    protected: bool,
    datasource: Option<String>,
}

#[derive(Serialize)]
pub struct DatasourcesView {
    datasources: Vec<Datasource>,
    /// Project environments with the datasource linked on this machine.
    environments: Vec<EnvView>,
    /// Datasource id → protected (its environment is, or it has none).
    protected: BTreeMap<String, bool>,
    /// Datasource id → last Sync or Applica on this Project.
    baselines: BTreeMap<String, Meta>,
    path: String,
}

fn view(state: &AppState) -> Res<DatasourcesView> {
    let path = ds_path()?;
    let all = Datasources::load(&path)?;
    let (config, root) = with_session(state, |s| Ok((s.project.config.clone(), s.project.root.clone())))?;
    let targets = Targets::load(&root)?;
    let environments = config.environments().into_iter().map(|e| EnvView { datasource: targets.0.get(&e.name).cloned(), name: e.name, color: e.color, protected: e.protected }).collect();
    let protected = all.datasources.iter().map(|d| (d.id.clone(), protected(&config, &targets, &d.id))).collect();
    let mut baselines = baseline::list(&root);
    baselines.retain(|id, m| all.get(id).is_some_and(|d| m.is_of(d)));
    Ok(DatasourcesView { datasources: all.datasources, environments, protected, baselines, path: path.to_string_lossy().into_owned() })
}

#[tauri::command(async)]
pub fn ds_list(state: State<'_, AppState>) -> Res<DatasourcesView> {
    view(&state)
}

/// Adds or replaces a datasource (`previous`: its id before an edit).
#[tauri::command(async)]
pub fn ds_save(state: State<'_, AppState>, ds: Datasource, previous: Option<String>) -> Res<DatasourcesView> {
    ds.validate()?;
    let path = ds_path()?;
    let mut all = Datasources::load(&path)?;
    let old = previous.as_deref().unwrap_or(&ds.id).to_string();
    if old != ds.id && all.get(&ds.id).is_some() {
        return Err(open_schema_core::tr!("Esiste già un datasource {}", "A datasource {} already exists", ds.id));
    }
    match all.datasources.iter_mut().find(|d| d.id == old) {
        Some(d) => {
            // The keyring flag follows the stored password, not the form.
            let keyring = d.keyring && old == ds.id;
            *d = Datasource { keyring, ..ds.clone() };
        }
        None => all.datasources.push(Datasource { keyring: false, ..ds.clone() }),
    }
    all.save(&path)?;
    if old != ds.id {
        let _ = OsKeyring.delete(&old);
        let root = root(&state)?;
        baseline::rename(&root, &old, &ds.id)?;
        rename_ignore(&root, &old, &ds.id)?;
        let mut t = Targets::load(&root)?;
        if let Some(env) = t.env_of(&old).map(String::from) {
            t.set(&env, Some(&ds.id));
            t.save(&root)?;
        }
    }
    view(&state)
}

#[tauri::command(async)]
pub fn ds_delete(state: State<'_, AppState>, id: String) -> Res<DatasourcesView> {
    let path = ds_path()?;
    let mut all = Datasources::load(&path)?;
    if all.get(&id).is_some_and(|d| d.keyring) {
        OsKeyring.delete(&id)?;
    }
    all.datasources.retain(|d| d.id != id);
    all.save(&path)?;
    let root = root(&state)?;
    baseline::remove(&root, &id)?;
    remove_ignore(&root, &id)?;
    let mut t = Targets::load(&root)?;
    if let Some(env) = t.env_of(&id).map(String::from) {
        t.set(&env, None);
        t.save(&root)?;
    }
    view(&state)
}

/// Saves (or with `None` removes) the password in the OS keyring.
#[tauri::command(async)]
pub fn ds_password(state: State<'_, AppState>, id: String, password: Option<String>) -> Res<DatasourcesView> {
    let path = ds_path()?;
    let mut all = Datasources::load(&path)?;
    let d = all.datasources.iter_mut().find(|d| d.id == id).ok_or_else(|| open_schema_core::tr!("Datasource {id} non trovato", "Datasource {id} not found"))?;
    match password.filter(|p| !p.is_empty()) {
        Some(p) => {
            OsKeyring.set(&id, &p)?;
            d.keyring = true;
        }
        None => {
            OsKeyring.delete(&id)?;
            d.keyring = false;
        }
    }
    all.save(&path)?;
    view(&state)
}

/// Tests a datasource as filled in the form; `password` (typed, not saved) wins over the stored ones.
#[tauri::command(async)]
pub async fn ds_test(ds: Datasource, password: Option<String>) -> Res<TestReport> {
    ds.validate()?;
    let var = password_env_var(&ds.id);
    let pw = password.filter(|p| !p.is_empty());
    let env = |k: &str| if k == var && pw.is_some() { pw.clone() } else { vars(k) };
    let mut ds = ds;
    if pw.is_some() {
        ds.keyring = false;
    }
    let secrets = Secrets { keyring: &OsKeyring, pgpass: if pw.is_some() { None } else { pgpass_path(&vars) }, env: &env };
    test_connection(driver(ds.dialect)?, &ds, &secrets).await
}

/// Asks where to put a new database in a file, and makes it, empty. The path comes from the dialog,
/// never from the webview. `None` when the user cancels.
#[tauri::command(async)]
pub fn ds_create_file(app: AppHandle) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let title = open_schema_core::lang::pick("Nuovo database", "New database");
    let picked = app.dialog().file().set_title(title).set_file_name("database.db").blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    open_schema_core::datasource::create_file(&path)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[tauri::command(async)]
pub fn target_set(state: State<'_, AppState>, env: String, id: Option<String>) -> Res<DatasourcesView> {
    let root = root(&state)?;
    let all = Datasources::load(&ds_path()?)?;
    if let Some(ds) = id.as_deref().and_then(|id| all.get(id)) {
        with_session(&state, |s| same_dialect(&s.project, ds))?;
    }
    let mut t = Targets::load(&root)?;
    t.set(&env, id.as_deref());
    t.save(&root)?;
    view(&state)
}

/// Saves the whole list of environments: name, color and protection in the Project, the links here.
#[tauri::command(async)]
pub fn envs_save(app: AppHandle, state: State<'_, AppState>, envs: Vec<EnvEdit>) -> Res<DatasourcesView> {
    let root = root(&state)?;
    let all = Datasources::load(&ds_path()?)?;
    let old = Targets::load(&root)?;
    let conflicts = with_session(&state, |s| {
        let (environments, targets) = edit_environments(&s.project.config.environments(), &old, envs)?;
        // A link that was there before is not checked again.
        for id in targets.0.values().filter(|id| old.env_of(id).is_none()) {
            let ds = all.get(id).ok_or_else(|| open_schema_core::tr!("Datasource {id} non trovato", "Datasource {id} not found"))?;
            same_dialect(&s.project, ds)?;
        }
        let conflicts = s.set_environments(environments)?;
        targets.save(&root)?;
        Ok(conflicts)
    })?;
    report_conflicts(&app, conflicts);
    view(&state)
}

#[derive(Serialize)]
pub struct CompareView {
    id: String,
    name: String,
    env: Option<String>,
    protected: bool,
    read_only: bool,
    database: String,
    version: String,
    ms: u32,
    first: bool,
    synced_at: Option<String>,
    changes: Vec<Change>,
    ignored: u32,
    unnamed: u32,
    warnings: Vec<String>,
    /// Files with uncommitted changes (warned on protected environments).
    uncommitted: Vec<String>,
    /// Of a database in a file: where it is, and its size in bytes.
    path: Option<String>,
    size: Option<u64>,
    /// How many of the tables that differ have `--` comments in the text of the database, never imported.
    commented: u32,
}

/// The file itself, not a link to it: the backup is made beside it.
fn file_of(ds: &Datasource) -> Option<std::path::PathBuf> {
    ds.path.as_ref()?;
    let path = ds.file().ok()?;
    Some(if path.is_symlink() { path.canonicalize().unwrap_or(path) } else { path })
}

#[derive(Serialize)]
pub struct SchemaView {
    name: String,
    db_tables: u32,
    project_tables: u32,
}

/// The schemas of the database (only that is read): the first step of Sync, Applica and Confronta.
#[tauri::command(async)]
pub async fn schemas_list(state: State<'_, AppState>, id: String) -> Res<Vec<SchemaView>> {
    let project = with_session(&state, |s| Ok(s.project.clone()))?;
    let all = Datasources::load(&ds_path()?)?;
    let target = by_id(&project, &all, &id)?;
    let secrets = Secrets { keyring: &OsKeyring, pgpass: pgpass_path(&vars), env: &vars };
    let list = list_schemas(driver(target.ds.dialect)?, &project, &target, &secrets).await?;
    Ok(list.into_iter().map(|s| SchemaView { name: s.name, db_tables: s.db_tables, project_tables: s.project_tables }).collect())
}

#[derive(Serialize)]
pub struct RowsView {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

/// Rows of one table of the database (READ ONLY), with an optional SQL condition and a row limit.
#[tauri::command(async)]
pub async fn table_read(state: State<'_, AppState>, id: String, schema: String, name: String, filter: String, limit: u32) -> Res<RowsView> {
    let project = with_session(&state, |s| Ok(s.project.clone()))?;
    let all = Datasources::load(&ds_path()?)?;
    let target = by_id(&project, &all, &id)?;
    let secrets = Secrets { keyring: &OsKeyring, pgpass: pgpass_path(&vars), env: &vars };
    let r = read_table(driver(target.ds.dialect)?, &target.ds, &secrets, &open_schema_core::model::QName::new(&schema, &name), &filter, limit).await?;
    Ok(RowsView { columns: r.columns, rows: r.rows })
}

/// Reads the database (READ ONLY) and compares it with the open Project, limited to `schemas` (empty = all).
#[tauri::command(async)]
pub async fn compare_run(state: State<'_, AppState>, pending: State<'_, Pending>, id: String, schemas: Vec<String>) -> Res<CompareView> {
    let project = with_session(&state, |s| Ok(s.project.clone()))?;
    let all = Datasources::load(&ds_path()?)?;
    let mut target = by_id(&project, &all, &id)?;
    target.ds.scope = schemas;
    let secrets = Secrets { keyring: &OsKeyring, pgpass: pgpass_path(&vars), env: &vars };
    let (conn, c) = run_compare(driver(target.ds.dialect)?, &project, target, &secrets).await?;
    let file = file_of(&c.target.ds);
    let differs = |q: &open_schema_core::model::QName| c.cmp.changes.iter().any(|x| x.key.name == *q && x.db.is_some());
    let v = CompareView {
        id: c.target.ds.id.clone(),
        name: c.target.ds.label().to_string(),
        env: c.target.env.clone(),
        protected: c.target.protected,
        read_only: c.target.ds.read_only,
        database: c.database.clone(),
        version: c.version.clone(),
        ms: c.ms,
        first: c.cmp.first,
        synced_at: c.meta.as_ref().map(|m| m.synced_at.clone()),
        changes: c.cmp.changes.clone(),
        ignored: c.cmp.ignored,
        unnamed: c.cmp.unnamed,
        warnings: c.warnings.clone(),
        uncommitted: uncommitted(&project.root),
        size: file.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()),
        path: file.map(|p| p.display().to_string()),
        commented: c.commented.iter().filter(|(q, _)| differs(q)).count() as u32,
    };
    *pending.lock().await = Some(Current { conn, compared: c, plan: None });
    Ok(v)
}

/// Imports the chosen database items into the Project (one undo step, no AI mark) and updates the
/// baseline. `ignore`: patterns to ignore from now on for this datasource (local).
#[tauri::command(async)]
pub async fn sync_import(app: AppHandle, state: State<'_, AppState>, pending: State<'_, Pending>, choice: SyncChoice, ignore: Vec<String>) -> Res<ApplyResult> {
    let mut guard = pending.lock().await;
    let cur = guard.as_ref().ok_or(open_schema_core::lang::pick("Nessun confronto in corso: premi di nuovo Sincronizza", "No comparison in progress: press Synchronize again"))?;
    let c = &cur.compared;
    let r = with_session(&state, |s| {
        let prepared = prepare_db(&c.db, &options(&s.project, &c.target)?);
        let ops = sync_ops(&s.project.schema, &prepared, &c.cmp, &choice)?;
        let patch = if ops.is_empty() { Default::default() } else { s.apply(ops.into_iter().map(Op::Model).collect(), None)? };
        finish_sync(&s.project, c, &choice)?;
        if !ignore.is_empty() {
            add_ignore(&s.project.root, &c.target.ds.id, &ignore)?;
        }
        Ok(s.result(patch))
    })?;
    schedule_autosave(&app, &state);
    *guard = None;
    Ok(r)
}

#[derive(Serialize)]
pub struct PlanView {
    /// Passed back to `apply_run`: a plan rebuilt meanwhile is never run in its place.
    token: u64,
    plan: Plan,
    script: String,
    database: String,
    protected: bool,
    read_only: bool,
}

/// The migration plan for the chosen items, with impact checks (READ ONLY). Kept for `apply_run`.
#[tauri::command(async)]
pub async fn plan_build(state: State<'_, AppState>, pending: State<'_, Pending>, selected: Vec<String>, options: PlanOptions) -> Res<PlanView> {
    let project = with_session(&state, |s| Ok(s.project.clone()))?;
    let mut guard = pending.lock().await;
    let cur = guard.as_mut().ok_or(open_schema_core::lang::pick("Nessun confronto in corso: premi di nuovo Applica", "No comparison in progress: press Apply again"))?;
    let p = build_plan(&mut cur.conn, &project, &cur.compared, &selected, &options).await?;
    let c = &cur.compared;
    let token = TOKENS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let v = PlanView { token, script: script(&p, &format!("{} → {} · {} {}", project.config.name, c.database, project.config.dialect.label(), c.version), &options), plan: p.clone(), database: c.database.clone(), protected: c.target.protected, read_only: c.target.ds.read_only };
    cur.plan = Some(Planned { plan: p, options, project, token });
    Ok(v)
}

#[derive(Serialize)]
pub struct ApplyView {
    outcome: Outcome,
    log: String,
}

/// Runs the plan with this `token` (the one the user saw). Refused by the core on `read_only`
/// datasources and, on protected environments, unless `confirm` is the real database name;
/// refused here when it has destructive steps and `destructive` (the user's confirmation) is false.
#[tauri::command(async)]
pub async fn apply_run(pending: State<'_, Pending>, token: u64, confirm: Option<String>, destructive: bool) -> Res<ApplyView> {
    let mut guard = pending.lock().await;
    let cur = guard.as_mut().ok_or(open_schema_core::lang::pick("Nessun confronto in corso", "No comparison in progress"))?;
    let planned = cur.plan.take().ok_or(open_schema_core::lang::pick("Nessun piano da eseguire", "No plan to run"))?;
    if planned.token != token {
        return Err(open_schema_core::lang::pick("Il piano è cambiato: controllalo di nuovo prima di eseguire", "The plan changed: check it again before running it").into());
    }
    if planned.plan.steps.iter().any(|s| s.destructive) && !destructive {
        return Err(open_schema_core::lang::pick("Il piano contiene operazioni distruttive non confermate", "The plan has destructive operations that are not confirmed").into());
    }
    // `read_only` and the environment as they are now, not as they were at compare time. Where to
    // write is not reloaded: `run_apply` goes to the database that was compared.
    let all = Datasources::load(&ds_path()?)?;
    let scope = cur.compared.target.ds.scope.clone();
    cur.compared.target = by_id(&planned.project, &all, &cur.compared.target.ds.id)?;
    cur.compared.target.ds.scope = scope;
    let project = planned.project;
    let outcome = run_apply(&cur.conn, &project, &cur.compared, &planned.plan, &planned.options, confirm.as_deref()).await?;
    let log = log(&outcome, &format!("{} → {}", project.config.name, cur.compared.database));
    *guard = None;
    Ok(ApplyView { outcome, log })
}

/// "Scarica log" / "Esporta .sql": asks where and writes the text.
#[tauri::command(async)]
pub fn save_text(app: AppHandle, name: String, content: String) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = app.dialog().file().set_title(open_schema_core::lang::pick("Salva", "Save")).set_file_name(&name).blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    std::fs::write(&path, content).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}
