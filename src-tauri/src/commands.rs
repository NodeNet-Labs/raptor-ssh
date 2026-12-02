//! Tauri glue: shared state, commands, and refresh triggers.
//!
//! Every refresh (launch, window focus, the Refresh button, socket edits)
//! emits [`REFRESH_STARTED_EVENT`] when it begins checking sockets and ends by
//! emitting [`SNAPSHOT_EVENT`] with the new [`Snapshot`]. Commands also
//! return the snapshot directly.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::agent::{AgentSocket, SshKey};
use crate::inventory::{self, Fetched, Snapshot};
use crate::settings::{KeyConfig, LoadStatus, Settings};

pub const SNAPSHOT_EVENT: &str = "snapshot-updated";
/// Sent when a socket check begins (not for re-merges); the next
/// [`SNAPSHOT_EVENT`] marks its end.
pub const REFRESH_STARTED_EVENT: &str = "refresh-started";

/// Focus refreshes are skipped if the last refresh finished this recently.
const FOCUS_DEBOUNCE: Duration = Duration::from_secs(2);

pub struct AppState {
    settings_path: PathBuf,
    settings: Mutex<Settings>,
    /// Shown to the user, e.g. "settings were corrupt and have been reset".
    warning: Option<String>,
    /// Set when the settings file can't safely be written (unknown location,
    /// or written by a newer version). Edits are refused instead of
    /// overwriting it.
    read_only: bool,
    live: Mutex<Live>,
    /// Held for the whole of a refresh or re-merge so they never interleave
    /// (an older result can't overwrite a newer one). Holds the time the last
    /// socket check finished, for the focus debounce.
    refresh_lock: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct Live {
    /// Last socket check results, re-used when only key settings change.
    fetched: Option<Fetched>,
    snapshot: Snapshot,
}

impl AppState {
    pub fn load() -> Self {
        let (settings_path, settings, warning, read_only) = match Settings::default_path() {
            Err(e) => (PathBuf::new(), Settings::default(), Some(e.to_string()), true),
            Ok(path) => match Settings::load(&path) {
                Ok((settings, LoadStatus::Loaded | LoadStatus::Missing)) => (path, settings, None, false),
                Ok((settings, LoadStatus::Recovered { backup, reason })) => {
                    let warning = format!(
                        "Your settings file couldn't be read ({reason}). It was moved to {} \
                         and Raptor SSH started with fresh settings.",
                        backup.display()
                    );
                    (path, settings, Some(warning), false)
                }
                Err(e) => {
                    let warning = format!(
                        "Couldn't load settings from {}: {e}. Changes won't be saved.",
                        path.display()
                    );
                    (path, Settings::default(), Some(warning), true)
                }
            },
        };

        Self {
            settings_path,
            settings: Mutex::new(settings),
            warning,
            read_only,
            live: Mutex::new(Live::default()),
            refresh_lock: Mutex::new(None),
        }
    }

    /// Check all sockets, merge, save if needed, store and emit. Blocking.
    pub fn refresh(&self, app: &AppHandle) -> Snapshot {
        let mut last = lock(&self.refresh_lock);
        let snapshot = self.fetch_and_apply(app);
        *last = Some(Instant::now());
        snapshot
    }

    /// Refresh unless one is running or one finished within [`FOCUS_DEBOUNCE`].
    pub fn refresh_if_idle(&self, app: &AppHandle) {
        let mut last = match self.refresh_lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        if last.is_some_and(|t| t.elapsed() < FOCUS_DEBOUNCE) {
            return;
        }
        self.fetch_and_apply(app);
        *last = Some(Instant::now());
    }

    /// Re-merge the last socket results without touching the sockets; used
    /// after key settings change, so the UI updates instantly.
    fn remerge(&self, app: &AppHandle) -> Snapshot {
        let guard = lock(&self.refresh_lock);
        let fetched = lock(&self.live).fetched.clone();
        match fetched {
            Some(fetched) => self.apply(app, fetched),
            None => {
                drop(guard);
                self.refresh(app)
            }
        }
    }

    /// Caller must hold `refresh_lock`.
    fn fetch_and_apply(&self, app: &AppHandle) -> Snapshot {
        let _ = app.emit(REFRESH_STARTED_EVENT, ());
        // Settings lock is released before any socket I/O.
        let targets = inventory::current_targets(&lock(&self.settings));
        let fetched = inventory::fetch_all(targets);
        self.apply(app, fetched)
    }

    /// Caller must hold `refresh_lock`.
    fn apply(&self, app: &AppHandle, fetched: Fetched) -> Snapshot {
        let snapshot = {
            let mut settings = lock(&self.settings);
            let (snapshot, changed) = inventory::merge(&mut settings, &fetched);
            if changed
                && !self.read_only
                && let Err(e) = settings.save(&self.settings_path)
            {
                eprintln!("raptor-ssh: failed to save settings: {e}");
            }
            snapshot
        };
        *lock(&self.live) = Live { fetched: Some(fetched), snapshot: snapshot.clone() };
        let _ = app.emit(SNAPSHOT_EVENT, &snapshot);
        snapshot
    }

    /// Apply `f` to a copy of the settings and save it; the in-memory
    /// settings only change if both succeed.
    fn update_settings(&self, f: impl FnOnce(&mut Settings) -> io::Result<()>) -> Result<(), String> {
        if self.read_only {
            return Err(self
                .warning
                .clone()
                .unwrap_or_else(|| "settings are read-only".into()));
        }
        let mut settings = lock(&self.settings);
        let mut next = settings.clone();
        f(&mut next).map_err(|e| e.to_string())?;
        next.save(&self.settings_path)
            .map_err(|e| format!("couldn't save settings: {e}"))?;
        *settings = next;
        Ok(())
    }

    /// A key to configure: the saved copy if configured, else the live one
    /// (with the socket it's on).
    fn find_key(&self, fingerprint: &str) -> Option<(SshKey, Option<PathBuf>)> {
        if let Some(configured) = lock(&self.settings).key(fingerprint) {
            return Some((configured.key.clone(), None));
        }
        lock(&self.live)
            .snapshot
            .keys
            .iter()
            .find(|k| k.key.fingerprint == fingerprint)
            .map(|k| (k.key.clone(), k.sockets.first().map(|s| s.path.clone())))
    }
}

/// Window focus handler: refresh in the background, debounced.
pub fn on_focus(app: &AppHandle) {
    if app.try_state::<AppState>().is_none() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().refresh_if_idle(&app));
}

/// Initial refresh at launch, in the background so the window opens immediately.
pub fn refresh_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().refresh(&app);
    });
}

// ---- commands ----
//
// Argument names are snake_case on the JS side too, matching the JSON shapes.

#[tauri::command(rename_all = "snake_case")]
pub fn get_snapshot(state: State<'_, AppState>) -> Snapshot {
    lock(&state.live).snapshot.clone()
}

/// A problem loading the settings file, to show once at startup.
#[tauri::command(rename_all = "snake_case")]
pub fn get_settings_warning(state: State<'_, AppState>) -> Option<String> {
    state.warning.clone()
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh(app: AppHandle) -> Result<Snapshot, String> {
    blocking(app, |app, state| Ok(state.refresh(app))).await
}

/// `path` may start with `~/`.
#[tauri::command(rename_all = "snake_case")]
pub async fn add_socket(app: AppHandle, name: String, path: String) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        let socket = AgentSocket::new(name.trim(), expand_tilde(&path));
        state.update_settings(|s| s.add_socket(socket))?;
        Ok(state.refresh(app))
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
    blocking(app, move |app, state| {
        let socket = AgentSocket::new(name.trim(), expand_tilde(&new_path));
        state.update_settings(|s| s.update_socket(&path, socket))?;
        Ok(state.refresh(app))
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_socket_enabled(app: AppHandle, path: PathBuf, enabled: bool) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        state.update_settings(|s| s.set_socket_enabled(&path, enabled))?;
        Ok(state.refresh(app))
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_socket(app: AppHandle, path: PathBuf) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        state.update_settings(|s| s.remove_socket(&path).map(drop))?;
        Ok(state.refresh(app))
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_include_env_socket(app: AppHandle, include: bool) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        state.update_settings(|s| {
            s.include_env_socket = include;
            Ok(())
        })?;
        Ok(state.refresh(app))
    })
    .await
}

/// Create or update a key's settings. An unconfigured key must currently be
/// online (it only exists in the live snapshot).
#[tauri::command(rename_all = "snake_case")]
pub async fn configure_key(app: AppHandle, fingerprint: String, config: KeyConfig) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        let (key, last_socket) = state
            .find_key(&fingerprint)
            .ok_or("This key isn't available anymore. Is its password manager still running?")?;
        state.update_settings(|s| s.configure_key(key, last_socket, config))?;
        Ok(state.remerge(app))
    })
    .await
}

/// Forget a key's settings. If its agent is offline, it disappears.
#[tauri::command(rename_all = "snake_case")]
pub async fn unconfigure_key(app: AppHandle, fingerprint: String) -> Result<Snapshot, String> {
    blocking(app, move |app, state| {
        state.update_settings(|s| s.unconfigure_key(&fingerprint).map(drop))?;
        Ok(state.remerge(app))
    })
    .await
}

// ---- helpers ----

/// Run `f` on Tauri's blocking pool: socket checks can take up to the agent
/// timeout and must never run on the main thread.
async fn blocking<T, F>(app: AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&app, state.inner())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim();
    let home = dirs::home_dir();
    match (path, home) {
        ("~", Some(home)) => home,
        (p, Some(home)) if p.starts_with("~/") => home.join(&p[2..]),
        (p, _) => PathBuf::from(p),
    }
}

/// Lock, ignoring poisoning: a panic elsewhere shouldn't brick the app.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expansion() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde(" ~/.ssh/agent.sock "), home.join(".ssh/agent.sock"));
        assert_eq!(expand_tilde("/abs/~/x"), PathBuf::from("/abs/~/x"));
        assert_eq!(expand_tilde("~other/x"), PathBuf::from("~other/x"));
    }
}
