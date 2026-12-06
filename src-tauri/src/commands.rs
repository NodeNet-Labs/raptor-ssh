//! Tauri glue: the commands, each run off the main thread.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use raptor_core::{App, AppView, IncludeOutcome, KeyConfig, Layout, Prefs, Settings};

/// The app, with its settings and ssh files in their real locations.
pub fn open_app() -> Result<App, String> {
    let settings_path = Settings::default_path().ok_or(
        "Couldn't find your config folder, so Raptor SSH has nowhere to keep its settings.",
    )?;
    App::open(settings_path, Layout::from_home_dir().ok())
}

// Argument names are snake_case on the JS side too, matching the JSON shapes.

/// The current state, without contacting any agent.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_view(app: AppHandle) -> Result<AppView, String> {
    blocking(app, |state| Ok(state.view())).await
}

/// A problem loading the settings file, to show once at startup.
#[tauri::command(rename_all = "snake_case")]
pub fn get_settings_warning(state: State<'_, App>) -> Option<String> {
    state.settings_warning().map(str::to_owned)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh(app: AppHandle) -> Result<AppView, String> {
    blocking(app, |state| Ok(state.refresh())).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_socket(app: AppHandle, name: String, path: String) -> Result<AppView, String> {
    blocking(app, move |state| state.add_socket(&name, &path)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_socket(app: AppHandle, path: PathBuf) -> Result<AppView, String> {
    blocking(app, move |state| state.remove_socket(&path)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn configure_key(
    app: AppHandle,
    fingerprint: String,
    config: KeyConfig,
) -> Result<AppView, String> {
    blocking(app, move |state| state.configure_key(&fingerprint, config)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn unconfigure_key(app: AppHandle, fingerprint: String) -> Result<AppView, String> {
    blocking(app, move |state| state.unconfigure_key(&fingerprint)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_prefs(app: AppHandle, prefs: Prefs) -> Result<AppView, String> {
    blocking(app, move |state| state.set_prefs(prefs)).await
}

#[derive(Serialize)]
pub struct AddIncludeResponse {
    outcome: IncludeOutcome,
    view: AppView,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_include(app: AppHandle) -> Result<AddIncludeResponse, String> {
    blocking(app, |state| {
        let (outcome, view) = state.add_include()?;
        Ok(AddIncludeResponse { outcome, view })
    })
    .await
}

/// Run `f` on Tauri's blocking pool: every command waits for the app's lock,
/// which a refresh holds while it checks the agents, so none may run on the
/// main thread.
async fn blocking<T, F>(app: AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(app.state::<App>().inner()))
        .await
        .map_err(|e| e.to_string())?
}
