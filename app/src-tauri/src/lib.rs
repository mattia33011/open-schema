//! Tauri shell around `open-schema-core`: one open Project per window, autosave ~1 s after the last
//! edit, and a file watcher that reloads external changes (SPEC §3.1).

mod datasource;
mod terminal;
mod update;

use notify::{RecursiveMode, Watcher};
use open_schema_cli::setup::{self, FileChange};
use open_schema_core::ddl::full_script;
use open_schema_core::dialect::{Dialect, DialectInfo};
use open_schema_core::import::foreign::{convert, detect, Conversion, NameStyle, SourceDialect};
use open_schema_core::git;
use open_schema_core::lang;
use open_schema_core::import::plan::{plan, ImportApplied, Placement, Resolution};
use open_schema_core::model::QName;
use open_schema_core::ops::DiagramOp;
use open_schema_core::project::Project;
use open_schema_core::reading;
use open_schema_core::session::{ApplyResult, Op, ProjectView, Session};
use open_schema_core::sql::write_table;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use terminal::{TermEvent, Terminals};

const AUTOSAVE: Duration = Duration::from_millis(1000);
const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// Quiet time after an external change before the app marks it `esterna` (SPEC §7.4).
const MARK_QUIET: Duration = Duration::from_millis(2000);

#[derive(Default)]
struct Open {
    session: Option<Session>,
    _watcher: Option<notify::RecommendedWatcher>,
}

#[derive(Default, Clone)]
struct AppState {
    open: Arc<Mutex<Open>>,
    /// Bumped on every edit; a pending autosave only runs if no newer edit arrived.
    edits: Arc<AtomicU64>,
    /// Bumped on every file event; a pending reload only runs for the latest burst.
    events: Arc<AtomicU64>,
    /// Paths touched since the last reload check.
    touched: Arc<Mutex<BTreeSet<PathBuf>>>,
    /// Bumped on every external change; marking runs after the last one.
    marking: Arc<AtomicU64>,
    /// Git HEAD when last checked: a moved HEAD means a checkout or pull, never marked.
    head: Arc<Mutex<Option<String>>>,
    terminals: Terminals,
}

type Res<T> = Result<T, String>;

/// The language chosen in the interface: for the messages of the core, and kept for the command line.
#[tauri::command]
fn set_language(lang: String) -> Res<()> {
    let lang = lang::Lang::from_code(&lang).unwrap_or(lang::Lang::En);
    lang::set(lang);
    lang::save(lang, &|k| std::env::var(k).ok()).map_err(|e| e.to_string())
}

fn with_session<T>(state: &AppState, f: impl FnOnce(&mut Session) -> Res<T>) -> Res<T> {
    // A panic elsewhere must not block every later save: recover the guard.
    let mut open = state.open.lock().unwrap_or_else(|e| e.into_inner());
    let s = open.session.as_mut().ok_or(open_schema_core::lang::pick("Nessun Progetto aperto", "No Project open"))?;
    f(s)
}

fn report_conflicts(app: &AppHandle, conflicts: Vec<String>) {
    if !conflicts.is_empty() {
        let _ = app.emit("project://conflicts", open_schema_core::tr!("Modificati anche fuori dall'app, non sovrascritti: {}", "Also changed outside the app, not overwritten: {}", conflicts.join(", ")));
    }
}

/// Saves pending edits; used by autosave and before closing.
/// Saves what is pending; nothing to save (and no error) when no Project is open, so the window
/// can still be closed from the start screen.
fn save_pending(state: &AppState) -> Res<Vec<String>> {
    let open = state.open.lock().unwrap_or_else(|e| e.into_inner()).session.is_some();
    if !open {
        return Ok(vec![]);
    }
    with_session(state, |s| if s.is_dirty() { s.save().map(|r| r.conflicts) } else { Ok(vec![]) })
}

fn save_now(app: &AppHandle, state: &AppState) -> Res<()> {
    report_conflicts(app, save_pending(state)?);
    Ok(())
}

fn schedule_autosave(app: &AppHandle, state: &AppState) {
    let n = state.edits.fetch_add(1, Ordering::SeqCst) + 1;
    let (app, state) = (app.clone(), state.clone());
    std::thread::spawn(move || {
        std::thread::sleep(AUTOSAVE);
        if state.edits.load(Ordering::SeqCst) != n {
            return; // a newer edit will save
        }
        if let Err(e) = save_now(&app, &state) {
            let _ = app.emit("project://save-failed", e);
        }
    });
}

/// Paths written by the session itself (atomic temp files) or outside the Project are ignored.
fn relevant(root: &Path, p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".open-schema-tmp") {
        return false;
    }
    let rel = p.strip_prefix(root).unwrap_or(p);
    let first = rel.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
    matches!(first, "schema" | "diagrams" | "open-schema.yaml")
}

fn watch(app: &AppHandle, state: &AppState, root: PathBuf) -> Res<notify::RecommendedWatcher> {
    let (app, state, r) = (app.clone(), state.clone(), root.clone());
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        // An agent asked the MCP server about some tables: shown on the diagram, nothing to reload.
        if ev.paths.iter().any(|p| p.ends_with(reading::FILE)) {
            let tables = reading::current(&r, reading::now());
            if !tables.is_empty() {
                let _ = app.emit("project://reading", tables);
            }
        }
        let paths: Vec<PathBuf> = ev.paths.into_iter().filter(|p| relevant(&r, p)).collect();
        if paths.is_empty() {
            return;
        }
        state.touched.lock().unwrap_or_else(|e| e.into_inner()).extend(paths);
        let n = state.events.fetch_add(1, Ordering::SeqCst) + 1;
        let (app, state) = (app.clone(), state.clone());
        std::thread::spawn(move || {
            std::thread::sleep(WATCH_DEBOUNCE);
            if state.events.load(Ordering::SeqCst) != n {
                return;
            }
            let touched = std::mem::take(&mut *state.touched.lock().unwrap_or_else(|e| e.into_inner()));
            let result = with_session(&state, |s| {
                // Our own autosave writes come back as events: skip the reload when every touched
                // file still holds exactly what the session wrote.
                let own = touched.iter().all(|p| {
                    let rel = p.strip_prefix(&s.project.root).unwrap_or(p).to_string_lossy().replace('\\', "/");
                    std::fs::read_to_string(p).ok().as_deref() == s.project.known_content(&rel)
                });
                if own {
                    return Ok((None, vec![]));
                }
                s.reload_from_disk().map(|(changed, conflicts)| (changed.map(|_| s.view()), conflicts))
            });
            match result {
                Ok((view, conflicts)) => {
                    if let Some(view) = view {
                        let _ = app.emit("project://reloaded", view);
                        schedule_marking(&app, &state);
                    }
                    report_conflicts(&app, conflicts);
                }
                Err(e) => {
                    let _ = app.emit("project://reload-failed", e);
                }
            }
        });
    })
    .map_err(|e| e.to_string())?;
    w.watch(&root, RecursiveMode::Recursive).map_err(|e| e.to_string())?;
    Ok(w)
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the files changed with Git: HEAD moved since `last` (updated) and the model files are
/// exactly the new HEAD's.
fn came_from_git(root: &Path, last: &mut Option<String>) -> bool {
    let head = git(root, &["rev-parse", "HEAD"]);
    let moved = head.is_some() && *last != head;
    *last = head;
    moved && git(root, &["status", "--porcelain", "--", "schema", "diagrams", "open-schema.yaml"]).is_some_and(|o| o.is_empty())
}

/// After 2 s without external changes: if Git moved HEAD and the model files match it, what came
/// with Git is accepted; otherwise unmarked changes are marked `esterna`.
fn schedule_marking(app: &AppHandle, state: &AppState) {
    let n = state.marking.fetch_add(1, Ordering::SeqCst) + 1;
    let (app, state) = (app.clone(), state.clone());
    std::thread::spawn(move || {
        std::thread::sleep(MARK_QUIET);
        if state.marking.load(Ordering::SeqCst) != n {
            return;
        }
        let result = with_session(&state, |s| {
            let from_git = came_from_git(&s.project.root, &mut state.head.lock().unwrap_or_else(|e| e.into_inner()));
            let patch = if from_git { s.realign_accepted()? } else { s.mark_external()? };
            if patch.is_some() {
                let conflicts = s.save()?.conflicts;
                return Ok((Some(s.view()), conflicts));
            }
            Ok((None, vec![]))
        });
        match result {
            Ok((view, conflicts)) => {
                if let Some(view) = view {
                    let _ = app.emit("project://reloaded", view);
                }
                report_conflicts(&app, conflicts);
            }
            Err(e) => {
                let _ = app.emit("project://save-failed", e);
            }
        }
    });
}

/// Connected agents get the current `AGENTS.md` section and entries when the app version changed.
fn refresh_agents(app: &AppHandle, root: &Path) {
    if !setup::outdated(root) {
        return;
    }
    let ids = setup::linked(root);
    let r = setup::plan_link(root, &ids).and_then(|p| setup::apply(root, &p));
    let _ = match r {
        Ok(files) => app.emit("project://notice", open_schema_core::tr!("Configurazione dei coding agent aggiornata: {}", "Coding agent configuration updated: {}", files.join(", "))),
        Err(e) => app.emit("project://notice", open_schema_core::tr!("Configurazione dei coding agent non aggiornata: {e}", "Coding agent configuration not updated: {e}")),
    };
}

fn install(app: &AppHandle, state: &AppState, project: Project) -> Res<ProjectView> {
    let root = project.root.clone();
    *state.head.lock().unwrap_or_else(|e| e.into_inner()) = git(&root, &["rev-parse", "HEAD"]);
    let mut session = Session::with_review(project)?;
    // Changes made while the app was closed are marked now (Git ones are accepted).
    if session.mark_external()?.is_some() {
        session.save()?;
    }
    refresh_agents(app, &root);
    let view = session.view();
    let watcher = watch(app, state, root)?;
    let mut open = state.open.lock().map_err(|_| open_schema_core::lang::pick("stato non disponibile", "state not available"))?;
    if let Some(s) = open.session.as_mut().filter(|s| s.is_dirty()) {
        s.save()?;
    }
    *open = Open { session: Some(session), _watcher: Some(watcher) };
    Ok(view)
}

#[tauri::command(async)]
fn project_open(app: AppHandle, state: State<'_, AppState>, path: String) -> Res<ProjectView> {
    install(&app, &state, Project::open(path)?)
}

#[tauri::command(async)]
fn project_create(app: AppHandle, state: State<'_, AppState>, path: String, name: String, dialect: Dialect) -> Res<ProjectView> {
    install(&app, &state, Project::create_for(dialect, path, &name)?)
}

/// The databases a new Project can be for, with what the interface shows for each.
#[tauri::command]
fn dialects() -> Vec<DialectInfo> {
    Dialect::offered()
}

/// Creates a Project in `path` from a DbSchema `.dbs` file; the UI then opens it like any other.
#[tauri::command(async)]
fn import_dbs(file: String, path: String) -> Res<open_schema_core::import::dbs::DbsImport> {
    const MAX: u64 = 256 * 1024 * 1024;
    let size = std::fs::metadata(&file).map_err(|e| format!("{file}: {e}"))?.len();
    if size > MAX {
        return Err(open_schema_core::tr!("{file}: file troppo grande ({} MB)", "{file}: file too large ({} MB)", size / 1024 / 1024));
    }
    let xml = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    open_schema_core::import::dbs::import_dbs(&xml, std::path::Path::new(&path))
}

#[tauri::command(async)]
fn project_close(state: State<'_, AppState>) -> Res<()> {
    let mut open = state.open.lock().map_err(|_| open_schema_core::lang::pick("stato non disponibile", "state not available"))?;
    if let Some(s) = open.session.as_mut().filter(|s| s.is_dirty()) {
        s.save()?;
    }
    *open = Open::default();
    Ok(())
}

#[tauri::command(async)]
fn project_view(state: State<'_, AppState>) -> Res<Option<ProjectView>> {
    let open = state.open.lock().map_err(|_| open_schema_core::lang::pick("stato non disponibile", "state not available"))?;
    Ok(open.session.as_ref().map(Session::view))
}

#[tauri::command(async)]
fn model_apply(app: AppHandle, state: State<'_, AppState>, ops: Vec<Op>, key: Option<String>) -> Res<ApplyResult> {
    let r = with_session(&state, |s| s.apply(ops, key).map(|p| s.result(p)))?;
    schedule_autosave(&app, &state);
    Ok(r)
}

/// DDL from another dialect, converted for review; nothing is changed yet.
#[tauri::command(async)]
fn import_convert(sql: String, dialect: Option<SourceDialect>, schema: String, style: Option<NameStyle>) -> Conversion {
    let dialect = dialect.unwrap_or_else(|| detect(&sql));
    convert(&sql, dialect, &schema, style.unwrap_or_default())
}

/// Adds the accepted Postgres statements to the open Project as one undoable step.
#[tauri::command(async)]
fn import_apply(app: AppHandle, state: State<'_, AppState>, sql: String, resolutions: BTreeMap<String, Resolution>, placement: Option<Placement>) -> Res<ImportApplied> {
    let r = with_session(&state, |s| {
        let mut p = plan(&s.project.schema, &sql, &resolutions, placement.as_ref())?;
        if let Some(at) = placement.as_ref().filter(|at| !s.project.diagrams.contains_key(&at.diagram)) {
            p.ops.insert(0, Op::Diagram(DiagramOp::CreateDiagram { path: at.diagram.clone(), name: open_schema_core::lang::pick("Principale", "Main").into() }));
        }
        let patch = s.apply(p.ops, None)?;
        Ok(ImportApplied { result: s.result(patch), skipped: p.skipped })
    })?;
    schedule_autosave(&app, &state);
    Ok(r)
}

/// Asks where to save a diagram export and writes it there. The path comes from the dialog, never
/// from the webview. Returns the chosen path, or `None` when the user cancels.
#[tauri::command(async)]
fn export_diagram(app: AppHandle, name: String, png_base64: Option<String>, svg: Option<String>, pdf_base64: Option<String>) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let ext = if png_base64.is_some() { "png" } else if pdf_base64.is_some() { "pdf" } else { "svg" };
    let stem: String = name.chars().filter(|c| c.is_alphanumeric() || "-_ ".contains(*c)).collect();
    let picked = app.dialog().file().set_title(open_schema_core::lang::pick("Esporta il diagramma", "Export the diagram")).set_file_name(format!("{stem}.{ext}")).add_filter(ext.to_uppercase(), &[ext]).blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let path = path.to_string_lossy().into_owned();
    write_export(&path, png_base64, svg, pdf_base64)?;
    Ok(Some(path))
}

/// Writes a PNG (base64, data URL allowed) or an SVG (text) at a path with the matching extension.
fn write_export(path: &str, png_base64: Option<String>, svg: Option<String>, pdf_base64: Option<String>) -> Res<()> {
    use base64::Engine;
    let lower = path.to_lowercase();
    let bytes = match (png_base64, svg, pdf_base64) {
        (Some(b), None, None) if lower.ends_with(".png") => base64::engine::general_purpose::STANDARD.decode(b.trim_start_matches("data:image/png;base64,")).map_err(|e| e.to_string())?,
        (None, Some(s), None) if lower.ends_with(".svg") => s.into_bytes(),
        (None, None, Some(b)) if lower.ends_with(".pdf") => {
            let bytes = base64::engine::general_purpose::STANDARD.decode(b.trim_start_matches("data:application/pdf;base64,")).map_err(|e| e.to_string())?;
            if !bytes.starts_with(b"%PDF-") { return Err(open_schema_core::lang::pick("Il contenuto non è un PDF", "The content is not a PDF").into()); }
            bytes
        }
        _ => return Err(open_schema_core::lang::pick("Serve un file .png, .svg o .pdf con il contenuto corrispondente", "A .png, .svg or .pdf file with matching content is needed").into()),
    };
    std::fs::write(path, bytes).map_err(|e| format!("{path}: {e}"))
}

/// What uses a table, or one of its columns (SPEC §3.3).
#[tauri::command(async)]
fn object_usages(state: State<'_, AppState>, table: QName, column: Option<String>) -> Res<Vec<open_schema_core::lint::Usage>> {
    with_session(&state, |s| Ok(open_schema_core::lint::usages(&s.project.schema, &s.project.diagrams, &table, column.as_deref())))
}

#[tauri::command(async)]
fn model_undo(app: AppHandle, state: State<'_, AppState>) -> Res<ApplyResult> {
    let r = with_session(&state, |s| s.undo().map(|p| s.result(p)))?;
    schedule_autosave(&app, &state);
    Ok(r)
}

#[tauri::command(async)]
fn model_redo(app: AppHandle, state: State<'_, AppState>) -> Res<ApplyResult> {
    let r = with_session(&state, |s| s.redo().map(|p| s.result(p)))?;
    schedule_autosave(&app, &state);
    Ok(r)
}

/// One coding agent as the "Collega" dialog shows it.
#[derive(serde::Serialize)]
struct AgentRow {
    #[serde(flatten)]
    agent: setup::Agent,
    found: bool,
    linked: bool,
}

#[derive(serde::Serialize)]
struct AgentsStatus {
    agents: Vec<AgentRow>,
    /// Where `open-schema` is found on the PATH, if it is.
    command: Option<String>,
}

fn search_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    setup::search_dirs(std::env::var_os("PATH").as_deref(), home.as_deref())
}

fn project_root(state: &AppState) -> Res<PathBuf> {
    with_session(state, |s| Ok(s.project.root.clone()))
}

#[tauri::command(async)]
fn agents_status(state: State<'_, AppState>) -> Res<AgentsStatus> {
    let root = project_root(&state)?;
    let dirs = search_dirs();
    let (found, linked) = (setup::detect(&dirs), setup::linked(&root));
    let names: &[&str] = if cfg!(windows) { &["open-schema.cmd", "open-schema.exe"] } else { &["open-schema"] };
    let command = dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned());
    let agents = setup::AGENTS.iter().map(|a| AgentRow { agent: setup::Agent { steps: lang::pick(a.steps, a.steps_en), ..*a }, found: found.contains(&a.id), linked: linked.contains(&a.id) }).collect();
    Ok(AgentsStatus { agents, command })
}

fn agents_plan(root: &Path, ids: &[String], unlink: bool) -> Res<Vec<FileChange>> {
    if unlink {
        Ok(setup::plan_unlink(root))
    } else {
        setup::plan_link(root, &ids.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

/// What "Collega" (or "Scollega" with `unlink`) would write; nothing is written.
#[tauri::command(async)]
fn agents_preview(state: State<'_, AppState>, ids: Vec<String>, unlink: bool) -> Res<Vec<FileChange>> {
    agents_plan(&project_root(&state)?, &ids, unlink)
}

/// Writes what the user saw in the preview. The plan is computed again here (never taken from the
/// webview) and must still be the one shown.
#[tauri::command(async)]
fn agents_apply(state: State<'_, AppState>, ids: Vec<String>, unlink: bool, preview: Vec<FileChange>) -> Res<Vec<String>> {
    let root = project_root(&state)?;
    let plan = agents_plan(&root, &ids, unlink)?;
    if plan != preview {
        return Err(open_schema_core::lang::pick("I file sono cambiati dopo l'anteprima: riaprila", "The files changed after the preview: open it again").into());
    }
    setup::apply(&root, &plan)
}

/// Makes the `open-schema` command available in terminals.
#[tauri::command(async)]
fn command_install() -> Res<String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).ok_or(open_schema_core::lang::pick("Cartella utente sconosciuta", "Unknown user folder"))?;
    setup::install_command(&setup::command_target(&exe, &|k| std::env::var_os(k)), &home).map(|p| p.to_string_lossy().into_owned())
}

/// A new terminal tab in the Project root (the home folder without a Project). `launch` starts
/// one of the known agents in it; with `analyze` it starts with the "Analizza" prompt for those
/// tables (empty = the whole Project).
#[tauri::command(async)]
fn term_open(state: State<'_, AppState>, cols: u16, rows: u16, launch: Option<String>, analyze: Option<Vec<String>>, on_event: Channel<TermEvent>) -> Res<u32> {
    let cwd = project_root(&state).ok().or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."));
    let agent = match &launch {
        Some(l) => Some(setup::AGENTS.iter().find(|a| a.launch == l).ok_or_else(|| open_schema_core::tr!("Agent sconosciuto: {l}", "Unknown agent: {l}"))?),
        None => None,
    };
    let (line, env) = match (agent, &analyze) {
        (Some(a), Some(tables)) => {
            let line = setup::launch_with_prompt(a, cfg!(windows)).ok_or_else(|| open_schema_core::tr!("{} non accetta un prompt iniziale", "{} does not accept an initial prompt", a.name))?;
            (Some(line), vec![(setup::PROMPT_VAR, setup::prompt_value(&open_schema_cli::guide::analyze_prompt(tables), cfg!(windows)))])
        }
        (None, Some(_)) => return Err(open_schema_core::lang::pick("Analizza richiede un coding agent", "Analyze needs a coding agent").into()),
        (a, None) => (a.map(|a| a.launch.to_string()), vec![]),
    };
    let id = state.terminals.open(&cwd, cols.max(2), rows.max(2), &env, move |e| {
        let _ = on_event.send(e);
    })?;
    if let Some(l) = line {
        state.terminals.write(id, &format!("{l}\r"))?;
    }
    Ok(id)
}

#[tauri::command(async)]
fn term_write(state: State<'_, AppState>, id: u32, data: String) -> Res<()> {
    state.terminals.write(id, &data)
}

#[tauri::command(async)]
fn term_resize(state: State<'_, AppState>, id: u32, cols: u16, rows: u16) -> Res<()> {
    state.terminals.resize(id, cols, rows)
}

#[tauri::command(async)]
fn term_close(state: State<'_, AppState>, id: u32) {
    state.terminals.close(id);
}

/// The whole schema as a dependency-ordered script.
#[tauri::command(async)]
fn ddl_full(state: State<'_, AppState>) -> Res<String> {
    with_session(&state, |s| {
        s.project.check_sql_files()?;
        Ok(full_script(&s.project.schema)?.join("\n\n") + "\n")
    })
}

/// Canonical file text of one table.
#[tauri::command(async)]
fn table_sql(state: State<'_, AppState>, table: QName) -> Res<String> {
    with_session(&state, |s| s.project.schema.tables.get(&table).map(write_table).ok_or_else(|| open_schema_core::tr!("Tabella {table} inesistente", "Table {table} does not exist")))
}

/// Documentation as one offline HTML file; the path comes from the save dialog, never the webview.
#[tauri::command(async)]
fn docs_export(app: AppHandle, state: State<'_, AppState>) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let html = with_session(&state, |s| open_schema_cli::docs::html(&s.project))?;
    let picked = app.dialog().file().set_title(open_schema_core::lang::pick("Esporta la documentazione", "Export the documentation")).set_file_name("documentazione.html").add_filter("HTML", &["html"]).blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    std::fs::write(&path, html).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// One diagram as an explorable HTML page with its tables' documentation; the path comes from the save dialog.
#[tauri::command(async)]
fn diagram_html_export(app: AppHandle, state: State<'_, AppState>, diagram: String, name: String) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let html = with_session(&state, |s| open_schema_cli::docs::html_of_diagram(&s.project, &diagram))?;
    let stem: String = name.chars().filter(|c| c.is_alphanumeric() || "-_ ".contains(*c)).collect();
    let picked = app.dialog().file().set_title(open_schema_core::lang::pick("Esporta il diagramma in HTML", "Export the diagram as HTML")).set_file_name(format!("{stem}.html")).add_filter("HTML", &["html"]).blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    std::fs::write(&path, html).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// After HEAD moved by a pull or a merge: what those commits changed is accepted, so it is never
/// marked `esterna` even while uncommitted local edits make the files differ from HEAD.
fn accept_pulled(state: &AppState) {
    let Ok(root) = project_root(state) else { return };
    let after = git(&root, &["rev-parse", "HEAD"]);
    let before = std::mem::replace(&mut *state.head.lock().unwrap_or_else(|e| e.into_inner()), after.clone());
    let (Some(b), Some(a)) = (before, after) else { return };
    if a == b {
        return;
    }
    let (Ok(old), Ok(new)) = (git::state_at(&root, Some(&b)), git::state_at(&root, Some(&a))) else { return };
    let _ = with_session(state, |s| s.accept_range(&old, &new));
}

#[tauri::command(async)]
fn git_info(state: State<'_, AppState>) -> Res<git::GitInfo> {
    Ok(git::info(&project_root(&state)?))
}

#[tauri::command(async)]
fn git_fetch(state: State<'_, AppState>) -> Res<()> {
    git::fetch(&project_root(&state)?)
}

/// Pending edits go to disk first, so Git sees them.
#[tauri::command(async)]
fn git_pull(app: AppHandle, state: State<'_, AppState>, stash: bool) -> Res<git::PullOutcome> {
    save_now(&app, &state)?;
    let r = git::pull(&project_root(&state)?, stash);
    accept_pulled(&state);
    r
}

#[tauri::command(async)]
fn git_stash_apply(state: State<'_, AppState>) -> Res<git::PullOutcome> {
    let r = git::stash_apply(&project_root(&state)?);
    accept_pulled(&state);
    r
}

#[tauri::command(async)]
fn git_resolve(state: State<'_, AppState>, path: String, side: git::Side) -> Res<()> {
    git::resolve(&project_root(&state)?, &path, side)
}

#[tauri::command(async)]
fn git_resolve_tool(state: State<'_, AppState>, path: String) -> Res<()> {
    git::resolve_with_tool(&project_root(&state)?, &path)
}

#[tauri::command(async)]
fn git_finish_merge(state: State<'_, AppState>) -> Res<()> {
    git::finish_merge(&project_root(&state)?)?;
    accept_pulled(&state);
    Ok(())
}

#[tauri::command(async)]
fn git_abort_merge(state: State<'_, AppState>) -> Res<()> {
    git::abort_merge(&project_root(&state)?)
}

#[tauri::command(async)]
fn git_draft(app: AppHandle, state: State<'_, AppState>) -> Res<git::CommitDraft> {
    save_now(&app, &state)?;
    let (root, current) = with_session(&state, |s| Ok((s.project.root.clone(), s.state())))?;
    git::draft(&root, &current)
}

/// The `AI-Assisted` trailer comes from the session's marks, never from the webview.
#[tauri::command(async)]
fn git_commit(app: AppHandle, state: State<'_, AppState>, message: String) -> Res<String> {
    save_now(&app, &state)?;
    let (root, assisted) = with_session(&state, |s| Ok((s.project.root.clone(), open_schema_core::review::assisted_by(&s.state()))))?;
    git::commit(&root, &message, &assisted)
}

#[tauri::command(async)]
fn git_push(state: State<'_, AppState>) -> Res<git::PushOutcome> {
    git::push(&project_root(&state)?)
}

#[tauri::command(async)]
fn git_refs(state: State<'_, AppState>) -> Res<Vec<git::RefInfo>> {
    git::refs(&project_root(&state)?)
}

#[tauri::command(async)]
fn git_diff(app: AppHandle, state: State<'_, AppState>, rev: String) -> Res<Vec<open_schema_core::review::ReviewItem>> {
    save_now(&app, &state)?;
    let (root, current) = with_session(&state, |s| Ok((s.project.root.clone(), s.state())))?;
    git::diff(&root, &current, &rev)
}

#[tauri::command(async)]
fn git_init(state: State<'_, AppState>, remote: Option<String>) -> Res<()> {
    git::init(&project_root(&state)?, remote.as_deref())
}

/// What a cloned folder holds: a Project, or else the `.dbs` models to offer for import.
#[tauri::command(async)]
fn clone_scan(path: String) -> open_schema_core::import::clone::CloneScan {
    open_schema_core::import::clone::scan_clone(Path::new(&path))
}

/// Clones into `into` (the folder the user picked); the UI then opens it as a Project.
#[tauri::command(async)]
fn git_clone(url: String, into: String) -> Res<()> {
    git::clone(&url, Path::new(&into))
}

/// Checks what a repository holds (a Project, or `.dbs` models) before cloning it.
#[tauri::command(async)]
fn git_probe(url: String) -> Res<git::RemoteScan> {
    git::probe(&url)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState::default())
        .manage(datasource::Pending::default())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(tauri_plugin_log::Builder::default().level(log::LevelFilter::Info).build())?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Never lose an edit made in the last second: save before closing, and stay open if
            // saving fails so the user can see why.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if let Err(e) = save_now(window.app_handle(), &state) {
                    api.prevent_close();
                    let _ = window.emit("project://save-failed", open_schema_core::tr!("Modifiche non salvate, chiusura annullata: {e}", "Changes not saved, closing cancelled: {e}"));
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            set_language,
            project_open,
            project_create,
            dialects,
            import_dbs,
            import_convert,
            import_apply,
            object_usages,
            export_diagram,
            project_close,
            project_view,
            model_apply,
            model_undo,
            model_redo,
            ddl_full,
            table_sql,
            agents_status,
            agents_preview,
            agents_apply,
            command_install,
            term_open,
            term_write,
            term_resize,
            term_close,
            datasource::ds_list,
            datasource::ds_save,
            datasource::ds_delete,
            datasource::ds_password,
            datasource::ds_test,
            datasource::target_set,
            datasource::envs_save,
            datasource::schemas_list,
            datasource::table_read,
            datasource::compare_run,
            datasource::sync_import,
            datasource::plan_build,
            datasource::apply_run,
            datasource::save_text,
            datasource::ds_create_file,
            docs_export,
            diagram_html_export,
            git_info,
            git_fetch,
            git_pull,
            git_stash_apply,
            git_resolve,
            git_resolve_tool,
            git_finish_merge,
            git_abort_merge,
            git_draft,
            git_commit,
            git_push,
            git_refs,
            git_diff,
            git_init,
            git_clone,
            git_probe,
            clone_scan,
            update::update_check,
            update::update_install
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Quitting the app (Cmd+Q, last window) also saves pending edits.
            if let tauri::RunEvent::ExitRequested { .. } = event {
                let _ = save_now(app, &app.state::<AppState>());
            }
            // No shell or agent outlives the app.
            if let tauri::RunEvent::Exit = event {
                app.state::<AppState>().terminals.close_all();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::relevant;
    use std::path::Path;

    #[test]
    fn only_project_files_trigger_a_reload() {
        let root = Path::new("/p");
        assert!(relevant(root, Path::new("/p/schema/public/a.sql")));
        assert!(relevant(root, Path::new("/p/diagrams/main.yaml")));
        assert!(relevant(root, Path::new("/p/open-schema.yaml")));
        assert!(!relevant(root, Path::new("/p/schema/public/a.sql.open-schema-tmp")));
        assert!(!relevant(root, Path::new("/p/.open-schema/baseline/x.sql")));
        assert!(!relevant(root, Path::new("/p/.open-schema/reading.json")));
        assert!(!relevant(root, Path::new("/p/.git/index")));
        assert!(!relevant(root, Path::new("/p/README.md")));
    }
}

#[cfg(test)]
mod reading_tests {
    use notify::{RecursiveMode, Watcher};
    use open_schema_core::{model::QName, reading};
    use std::time::Duration;

    /// The system's file events name the note by its final path, whatever the way it is written.
    #[test]
    fn a_note_of_the_mcp_server_reaches_the_watcher() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".open-schema")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            if e.is_ok_and(|e| e.paths.iter().any(|p| p.ends_with(reading::FILE))) {
                let _ = tx.send(());
            }
        })
        .unwrap();
        w.watch(dir.path(), RecursiveMode::Recursive).unwrap();
        reading::note(dir.path(), [&QName::new("public", "a")], reading::now());
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(reading::current(dir.path(), reading::now()).contains_key("public.a"));
    }
}

#[cfg(test)]
mod close_tests {
    use super::{save_pending, AppState};
    use open_schema_core::project::Project;
    use open_schema_core::session::Session;

    #[test]
    fn closing_without_a_project_has_nothing_to_save() {
        // The window must close from the start screen: no Project is not an error.
        assert_eq!(save_pending(&AppState::default()), Ok(vec![]));
    }

    #[test]
    fn closing_with_a_clean_project_saves_nothing_and_still_works() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::default();
        state.open.lock().unwrap().session = Some(Session::new(Project::create(dir.path(), "p").unwrap()));
        assert_eq!(save_pending(&state), Ok(vec![]));
    }
}

#[cfg(test)]
mod export_tests {
    use super::write_export as export_file_at;

    #[test]
    fn exports_png_svg_and_pdf_only_with_matching_extension() {
        let dir = std::env::temp_dir().join(format!("os-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("d.PNG").to_string_lossy().into_owned();
        export_file_at(&png, Some("data:image/png;base64,iVBORw0K".into()), None, None).unwrap();
        assert_eq!(&std::fs::read(&png).unwrap()[..4], b"\x89PNG");
        let svg = dir.join("d.svg").to_string_lossy().into_owned();
        export_file_at(&svg, None, Some("<svg/>".into()), None).unwrap();
        assert_eq!(std::fs::read_to_string(&svg).unwrap(), "<svg/>");
        assert!(export_file_at(&svg, Some("iVBO".into()), None, None).is_err());
        assert!(export_file_at(&png, None, Some("<svg/>".into()), None).is_err());
        assert!(export_file_at(&png, Some("not base64!".into()), None, None).is_err());
        assert!(export_file_at(&dir.join("x.txt").to_string_lossy(), None, Some("x".into()), None).is_err());
        let pdf = dir.join("d.pdf").to_string_lossy().into_owned();
        export_file_at(&pdf, None, None, Some("data:application/pdf;base64,JVBERi0xLjQK".into())).unwrap();
        assert_eq!(&std::fs::read(&pdf).unwrap()[..5], b"%PDF-");
        assert!(export_file_at(&pdf, None, None, Some("aGVsbG8=".into())).is_err()); // not a PDF
        assert!(export_file_at(&png, None, None, Some("JVBERi0xLjQK".into())).is_err()); // wrong extension
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod git_tests {
    use super::{came_from_git, git};
    use std::fs;

    #[test]
    fn only_a_moved_head_with_matching_files_counts_as_git() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let mut last = None;
        assert!(!came_from_git(r, &mut last), "not a repository");
        let run = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(r).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "t"]);
        fs::create_dir_all(r.join("schema")).unwrap();
        fs::write(r.join("schema/a.sql"), "CREATE TABLE a (x int);").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "one"]);
        assert!(came_from_git(r, &mut last), "first HEAD seen after a commit");
        assert!(!came_from_git(r, &mut last), "HEAD did not move");
        fs::write(r.join("schema/a.sql"), "CREATE TABLE a (y int);").unwrap();
        run(&["commit", "-qam", "two"]);
        fs::write(r.join("schema/b.sql"), "CREATE TABLE b (x int);").unwrap();
        assert!(!came_from_git(r, &mut last), "moved, but the files differ from HEAD");
        assert_eq!(last, git(r, &["rev-parse", "HEAD"]));
    }
}
