//! Updates of the app itself, from the GitHub releases (`plugins.updater` in tauri.conf.json). The
//! package is installed only if it carries the signature of the project's key for that very version.

use crate::{save_now, AppState, Res};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Serialize)]
pub struct UpdateInfo {
    version: String,
    /// What is new, by language code. English is the one every manifest has.
    notes: BTreeMap<String, String>,
}

/// `notes` of the manifest is in English; `notes_by_language` is ours, and older manifests lack it.
fn notes(body: Option<String>, manifest: &serde_json::Value) -> BTreeMap<String, String> {
    let translated = manifest["notes_by_language"].as_object().into_iter().flatten().filter_map(|(l, t)| Some((l.clone(), t.as_str()?.to_string())));
    body.map(|b| ("en".to_string(), b)).into_iter().chain(translated).collect()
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
    Ok(find(&app).await?.map(|u| UpdateInfo { notes: notes(u.body, &u.raw_json), version: u.version }))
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

#[cfg(test)]
mod tests {
    use super::notes;
    use serde_json::json;

    #[test]
    fn notes_come_in_every_language_of_the_manifest() {
        let all = notes(Some("New".into()), &json!({ "notes": "New", "notes_by_language": { "it": "Nuovo", "de": 3 } }));
        assert_eq!(all.into_iter().collect::<Vec<_>>(), [("en".to_string(), "New".to_string()), ("it".into(), "Nuovo".into())]);
    }

    #[test]
    fn older_manifests_have_only_english_or_nothing() {
        assert_eq!(notes(Some("New".into()), &json!({ "notes": "New" })).into_keys().collect::<Vec<_>>(), ["en"]);
        assert!(notes(None, &json!({ "notes_by_language": "x" })).is_empty());
    }
}
