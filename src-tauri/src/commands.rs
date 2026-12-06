//! Tauri glue: the commands, the refresh triggers, and the events [`App`]
//! sends, emitted to the frontend.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::app::{App, AppEvent};
use crate::inventory::Snapshot;
use crate::output::{self, IncludeOutcome, Layout};
use crate::settings::{AgentSocket, KeyConfig, Settings};
use crate::sockets::expand_tilde;

pub const SNAPSHOT_EVENT: &str = "snapshot-updated";
/// Sent when a socket check begins (not for re-merges); the next
/// [`SNAPSHOT_EVENT`] marks its end.
pub const REFRESH_STARTED_EVENT: &str = "refresh-started";

/// The app, with its settings and ssh files in their real locations.
pub fn open_app(handle: AppHandle) -> App {
    App::open(
        Settings::default_path(),
        Layout::from_home_dir().ok(),
        Box::new(move |event| emit(&handle, event)),
    )
}

fn emit(handle: &AppHandle, event: AppEvent) {
    let _ = match event {
        AppEvent::RefreshStarted => handle.emit(REFRESH_STARTED_EVENT, ()),
        AppEvent::Snapshot(snapshot) => handle.emit(SNAPSHOT_EVENT, snapshot),
    };
}

/// Window focus handler: if enabled in the settings, refresh in the
/// background, debounced.
pub fn on_focus(app: &AppHandle) {
    match app.try_state::<App>() {
        Some(state) if state.refresh_on_focus() => {}
        _ => return,
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<App>().refresh_if_idle());
}

/// At launch: refresh in the background (so the window opens immediately)
/// if enabled in the settings, else show the saved keys unchecked.
pub fn on_launch(app: &AppHandle) {
    let state = app.state::<App>();
    if !state.refresh_on_launch() {
        state.show_unchecked();
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<App>().refresh();
    });
}

// ---- commands ----
//
// Argument names are snake_case on the JS side too, matching the JSON shapes.

/// `None` while the launch refresh is still running.
#[tauri::command(rename_all = "snake_case")]
pub fn get_snapshot(state: State<'_, App>) -> Option<Snapshot> {
    state.snapshot()
}

/// A problem loading the settings file, to show once at startup.
#[tauri::command(rename_all = "snake_case")]
pub fn get_settings_warning(state: State<'_, App>) -> Option<String> {
    state.settings_warning().map(str::to_owned)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh(app: AppHandle) -> Result<Snapshot, String> {
    blocking(app, |state| Ok(state.refresh())).await
}

/// `path` may start with `~/`.
#[tauri::command(rename_all = "snake_case")]
pub async fn add_socket(app: AppHandle, name: String, path: String) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        let socket = AgentSocket::new(name.trim(), expand_tilde(&path));
        state.update_settings(|s| s.add_socket(socket))?;
        Ok(state.refresh())
    })
    .await
}

/// Rename and/or move the socket currently at `path`. `new_path` may start with `~/`.
#[tauri::command(rename_all = "snake_case")]
pub async fn update_socket(
    app: AppHandle,
    path: PathBuf,
    name: String,
    new_path: String,
) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        let socket = AgentSocket::new(name.trim(), expand_tilde(&new_path));
        state.update_settings(|s| s.update_socket(&path, socket))?;
        Ok(state.refresh())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_socket_enabled(
    app: AppHandle,
    path: PathBuf,
    enabled: bool,
) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| s.set_socket_enabled(&path, enabled))?;
        Ok(state.refresh())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_socket(app: AppHandle, path: PathBuf) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| s.remove_socket(&path).map(drop))?;
        Ok(state.refresh())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_include_env_socket(app: AppHandle, include: bool) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| {
            s.include_env_socket = include;
            Ok(())
        })?;
        Ok(state.refresh())
    })
    .await
}

/// Create or update a key's settings. An unconfigured key must currently be
/// online (it only exists in the live snapshot).
#[tauri::command(rename_all = "snake_case")]
pub async fn configure_key(
    app: AppHandle,
    fingerprint: String,
    config: KeyConfig,
) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        let (key, last_socket) = state
            .find_key(&fingerprint)
            .ok_or("This key isn't available anymore. Is its password manager still running?")?;
        state.update_settings(|s| s.configure_key(key, last_socket, config))?;
        Ok(state.remerge())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_hide_include_prompt(app: AppHandle, hide: bool) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| {
            s.hide_include_prompt = hide;
            Ok(())
        })?;
        Ok(state.remerge())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_refresh_on_launch(app: AppHandle, enabled: bool) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| {
            s.refresh_on_launch = enabled;
            Ok(())
        })?;
        Ok(state.remerge())
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_refresh_on_focus(app: AppHandle, enabled: bool) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| {
            s.refresh_on_focus = enabled;
            Ok(())
        })?;
        Ok(state.remerge())
    })
    .await
}

#[derive(Serialize)]
pub struct AddIncludeResponse {
    outcome: IncludeOutcome,
    snapshot: Snapshot,
}

/// Add the Include line to the top of `~/.ssh/config`, after backing it up.
#[tauri::command(rename_all = "snake_case")]
pub async fn add_include(app: AppHandle) -> Result<AddIncludeResponse, String> {
    blocking(app, |state| {
        let layout = state.layout().ok_or("Couldn't find your home folder.")?;
        let outcome = output::add_include(layout).map_err(|e| {
            format!(
                "Couldn't update {}: {e}",
                layout.display(&layout.main_config())
            )
        })?;
        Ok(AddIncludeResponse {
            outcome,
            snapshot: state.remerge(),
        })
    })
    .await
}

/// Forget a key's settings. If its agent is offline, it disappears.
#[tauri::command(rename_all = "snake_case")]
pub async fn unconfigure_key(app: AppHandle, fingerprint: String) -> Result<Snapshot, String> {
    blocking(app, move |state| {
        state.update_settings(|s| s.unconfigure_key(&fingerprint).map(drop))?;
        Ok(state.remerge())
    })
    .await
}

// ---- helpers ----

/// Run `f` on Tauri's blocking pool: socket checks can take up to the agent
/// timeout and must never run on the main thread.
async fn blocking<T, F>(app: AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(app.state::<App>().inner()))
        .await
        .map_err(|e| e.to_string())?
}
