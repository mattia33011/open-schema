//! Updates of the app itself, from the GitHub releases (`plugins.updater` in tauri.conf.json). The
//! package is installed only if it carries the signature of the project's key for that very version.

use crate::{save_now, AppState, Res};
use serde::Serialize;
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

/// Bytes so far, and in all when the server says it. At the end (`installing`) the app restarts.
#[derive(Clone, Serialize)]
pub struct Progress {
    done: u64,
    total: Option<u64>,
    installing: bool,
}

async fn find(app: &AppHandle) -> Res<Option<Update>> {
    let closing = app.clone();
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(20))
        // On Windows the installer takes over at once: what `RunEvent::Exit` does is done here.
        .on_before_exit(move || closing.state::<AppState>().terminals.close_all())
        .build()
        .map_err(|e| open_schema_core::tr!("Aggiornamenti non disponibili: {e}", "Updates not available: {e}"))?;
    updater.check().await.map_err(|e| open_schema_core::tr!("Impossibile controllare gli aggiornamenti: {e}", "Cannot check for updates: {e}"))
}

/// The newer version, if there is one.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Res<Option<UpdateInfo>> {
    Ok(find(&app).await?.map(|u| UpdateInfo { version: u.version, notes: u.body }))
}

/// Downloads, saves the open Project, installs and restarts. Nothing is installed if saving fails.
#[tauri::command]
pub async fn update_install(app: AppHandle, state: State<'_, AppState>, on_progress: Channel<Progress>) -> Res<()> {
    let mut update = find(&app).await?.ok_or(open_schema_core::lang::pick("Hai già l'ultima versione", "You already have the latest version"))?;
    update.timeout = None; // that was for the check: a slow download may take minutes
    let mut done = 0;
    let bytes = update
        .download(
            |n, total| {
                done += n as u64;
                let _ = on_progress.send(Progress { done, total, installing: false });
            },
            || {},
        )
        .await
        .map_err(|e| open_schema_core::tr!("Aggiornamento non scaricato: {e}", "Update not downloaded: {e}"))?;
    let _ = on_progress.send(Progress { done, total: Some(done), installing: true });
    save_now(&app, &state).map_err(|e| open_schema_core::tr!("Modifiche non salvate, aggiornamento annullato: {e}", "Changes not saved, update cancelled: {e}"))?;
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| open_schema_core::tr!("Aggiornamento non installato: {e}", "Update not installed: {e}"))?;
    app.request_restart(); // through ExitRequested and Exit: saves again and closes the terminals
    Ok(())
}
