//! Tauri glue: each command runs one app action off the main thread and
//! returns the new state.

use tauri::{AppHandle, Manager};

use raptor::app::{App, State};
use raptor::settings::Host;

// Argument names are snake_case on the JS side too, matching the JSON shapes.

#[tauri::command(rename_all = "snake_case")]
pub async fn scan(app: AppHandle) -> Result<State, String> {
    blocking(app, App::scan).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_key(app: AppHandle, fingerprint: String, name: String) -> Result<State, String> {
    blocking(app, move |raptor| raptor.save_key(&fingerprint, &name)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_key(app: AppHandle, fingerprint: String) -> Result<State, String> {
    blocking(app, move |raptor| raptor.remove_key(&fingerprint)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn put_host(
    app: AppHandle,
    replacing: Option<String>,
    host: Host,
) -> Result<State, String> {
    blocking(app, move |raptor| {
        raptor.put_host(replacing.as_deref(), host)
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_host(app: AppHandle, alias: String) -> Result<State, String> {
    blocking(app, move |raptor| raptor.remove_host(&alias)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_extra_socket_paths(app: AppHandle, paths: Vec<String>) -> Result<State, String> {
    blocking(app, move |raptor| raptor.set_extra_socket_paths(paths)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn install_include(app: AppHandle) -> Result<State, String> {
    blocking(app, App::install_include).await
}

/// Run `action` on Tauri's blocking pool: every action waits for the app's
/// lock, which a scan holds while it asks the agents, so none may run on the
/// main thread. Fails only if the action panicked.
async fn blocking<F>(app: AppHandle, action: F) -> Result<State, String>
where
    F: FnOnce(&App) -> State + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || action(app.state::<App>().inner()))
        .await
        .map_err(|e| e.to_string())
}
