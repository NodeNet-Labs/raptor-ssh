//! The app's state and behaviour, independent of Tauri.
//!
//! Every refresh (launch and window focus when enabled in the settings, the
//! Refresh button, socket edits) sends [`AppEvent::RefreshStarted`] when it
//! begins checking sockets and ends by sending [`AppEvent::Snapshot`] with
//! the new [`Snapshot`]. Methods also return the snapshot directly.
//!
//! With the launch check off, the app starts from [`inventory::unchecked`]
//! and contacts no agent until something asks for a refresh.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use crate::agent::{AgentSocket, SshKey};
use crate::fsutil::expand_tilde;
use crate::inventory::{self, Fetched, Snapshot};
use crate::output::{self, IncludeOutcome, Layout, OutputStatus};
use crate::settings::{KeyConfig, Settings, SettingsStore};

/// Focus refreshes are skipped if the last refresh finished this recently.
const FOCUS_DEBOUNCE: Duration = Duration::from_secs(2);

pub enum AppEvent<'a> {
    /// A socket check began (not sent for re-merges); the next
    /// [`AppEvent::Snapshot`] marks its end.
    RefreshStarted,
    Snapshot(&'a Snapshot),
}

pub type EventSink = Box<dyn Fn(AppEvent<'_>) + Send + Sync>;

pub struct App {
    settings: SettingsStore,
    live: Mutex<Live>,
    /// Held for the whole of a refresh or re-merge so they never interleave
    /// (an older result can't overwrite a newer one). Holds the time the last
    /// socket check finished, for the focus debounce.
    refresh_lock: Mutex<Option<Instant>>,
    /// Where the generated ssh files go; `None` if home is unknown.
    layout: Option<Layout>,
    /// Off while settings are read-only, and after a reset of corrupt
    /// settings until the user's first change: generating from empty
    /// defaults would delete every Host block and .pub file.
    generate_enabled: AtomicBool,
    /// Last failure writing the generated files.
    output_error: Mutex<Option<String>>,
    /// Sent while the refresh lock is held, so events arrive in order.
    emit: EventSink,
}

#[derive(Default)]
struct Live {
    /// Last socket check results, re-used when only key settings change.
    /// `None` until the first check.
    fetched: Option<Fetched>,
    /// `None` until the launch refresh finishes (or the unchecked snapshot
    /// is shown), so the UI can tell "loading" from "not checked".
    snapshot: Option<Snapshot>,
}

impl App {
    pub fn open(
        settings_path: io::Result<PathBuf>,
        layout: Option<Layout>,
        emit: EventSink,
    ) -> Self {
        let settings = SettingsStore::open(settings_path);
        let generate_enabled = !settings.is_read_only() && !settings.was_recovered();
        let app = Self {
            settings,
            live: Mutex::new(Live::default()),
            refresh_lock: Mutex::new(None),
            layout,
            generate_enabled: AtomicBool::new(generate_enabled),
            output_error: Mutex::new(None),
            emit,
        };
        // Recreate the files in case they were deleted by hand.
        app.settings.read(|settings| app.generate(settings));
        app
    }

    /// `None` while the launch refresh is still running.
    pub fn snapshot(&self) -> Option<Snapshot> {
        lock(&self.live).snapshot.clone()
    }

    /// A problem loading the settings file, to show once at startup.
    pub fn settings_warning(&self) -> Option<&str> {
        self.settings.warning()
    }

    pub fn refresh_on_launch(&self) -> bool {
        self.settings.read(|s| s.refresh_on_launch)
    }

    pub fn refresh_on_focus(&self) -> bool {
        self.settings.read(|s| s.refresh_on_focus)
    }

    /// Check all sockets, merge, save if needed, store and emit. Blocking.
    pub fn refresh(&self) -> Snapshot {
        let mut last = lock(&self.refresh_lock);
        let snapshot = self.fetch_and_apply();
        *last = Some(Instant::now());
        snapshot
    }

    /// Refresh unless one is running or one finished within [`FOCUS_DEBOUNCE`].
    pub fn refresh_if_idle(&self) {
        let mut last = match self.refresh_lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        if last.is_some_and(|t| t.elapsed() < FOCUS_DEBOUNCE) {
            return;
        }
        self.fetch_and_apply();
        *last = Some(Instant::now());
    }

    /// Re-merge the last socket results without touching the sockets; used
    /// after key and app settings change, so the UI updates instantly. If
    /// the agents haven't been checked yet, they still aren't.
    fn remerge(&self) -> Snapshot {
        let _guard = lock(&self.refresh_lock);
        let fetched = lock(&self.live).fetched.clone();
        match fetched {
            Some(fetched) => self.apply(fetched),
            None => self.apply_unchecked(),
        }
    }

    /// Show the saved keys without checking any socket. Used at launch when
    /// the launch refresh is off.
    pub fn show_unchecked(&self) {
        let _guard = lock(&self.refresh_lock);
        self.apply_unchecked();
    }

    // ---- edits ----
    //
    // Each saves the settings, regenerates the ssh files and returns the new
    // snapshot. Socket changes check the agents again; the rest re-merge.

    /// `path` may start with `~/`.
    pub fn add_socket(&self, name: &str, path: &str) -> Result<Snapshot, String> {
        let socket = AgentSocket::new(name.trim(), expand_tilde(path));
        self.update_settings(|s| s.add_socket(socket))?;
        Ok(self.refresh())
    }

    /// Rename and/or move the socket currently at `path`. `new_path` may
    /// start with `~/`.
    pub fn update_socket(
        &self,
        path: &Path,
        name: &str,
        new_path: &str,
    ) -> Result<Snapshot, String> {
        let socket = AgentSocket::new(name.trim(), expand_tilde(new_path));
        self.update_settings(|s| s.update_socket(path, socket))?;
        Ok(self.refresh())
    }

    pub fn set_socket_enabled(&self, path: &Path, enabled: bool) -> Result<Snapshot, String> {
        self.update_settings(|s| s.set_socket_enabled(path, enabled))?;
        Ok(self.refresh())
    }

    pub fn remove_socket(&self, path: &Path) -> Result<Snapshot, String> {
        self.update_settings(|s| s.remove_socket(path).map(drop))?;
        Ok(self.refresh())
    }

    pub fn set_include_env_socket(&self, include: bool) -> Result<Snapshot, String> {
        self.update_settings(|s| {
            s.include_env_socket = include;
            Ok(())
        })?;
        Ok(self.refresh())
    }

    /// Create or update a key's settings. An unconfigured key must currently
    /// be online (it only exists in the live snapshot).
    pub fn configure_key(&self, fingerprint: &str, config: KeyConfig) -> Result<Snapshot, String> {
        let (key, last_socket) = self
            .find_key(fingerprint)
            .ok_or("This key isn't available anymore. Is its password manager still running?")?;
        self.update_settings(|s| s.configure_key(key, last_socket, config))?;
        Ok(self.remerge())
    }

    /// Forget a key's settings. If its agent is offline, it disappears.
    pub fn unconfigure_key(&self, fingerprint: &str) -> Result<Snapshot, String> {
        self.update_settings(|s| s.unconfigure_key(fingerprint).map(drop))?;
        Ok(self.remerge())
    }

    pub fn set_hide_include_prompt(&self, hide: bool) -> Result<Snapshot, String> {
        self.update_settings(|s| {
            s.hide_include_prompt = hide;
            Ok(())
        })?;
        Ok(self.remerge())
    }

    pub fn set_refresh_on_launch(&self, enabled: bool) -> Result<Snapshot, String> {
        self.update_settings(|s| {
            s.refresh_on_launch = enabled;
            Ok(())
        })?;
        Ok(self.remerge())
    }

    pub fn set_refresh_on_focus(&self, enabled: bool) -> Result<Snapshot, String> {
        self.update_settings(|s| {
            s.refresh_on_focus = enabled;
            Ok(())
        })?;
        Ok(self.remerge())
    }

    /// Add the Include line to the top of `~/.ssh/config`, after backing it up.
    pub fn add_include(&self) -> Result<(IncludeOutcome, Snapshot), String> {
        let layout = self
            .layout
            .as_ref()
            .ok_or("Couldn't find your home folder.")?;
        let outcome = output::add_include(layout).map_err(|e| {
            format!(
                "Couldn't update {}: {e}",
                layout.display(&layout.main_config())
            )
        })?;
        Ok((outcome, self.remerge()))
    }

    // ---- internals ----

    /// Caller must hold `refresh_lock`.
    fn apply_unchecked(&self) -> Snapshot {
        let snapshot = self.settings.read(|settings| {
            let mut snapshot = inventory::unchecked(settings);
            self.annotate(&mut snapshot, settings);
            snapshot
        });
        *lock(&self.live) = Live {
            fetched: None,
            snapshot: Some(snapshot.clone()),
        };
        (self.emit)(AppEvent::Snapshot(&snapshot));
        snapshot
    }

    /// Caller must hold `refresh_lock`.
    fn fetch_and_apply(&self) -> Snapshot {
        (self.emit)(AppEvent::RefreshStarted);
        // Settings lock is released before any socket I/O.
        let targets = self.settings.read(inventory::current_targets);
        let fetched = inventory::fetch_all(targets);
        self.apply(fetched)
    }

    /// Caller must hold `refresh_lock`.
    fn apply(&self, fetched: Fetched) -> Snapshot {
        let snapshot = {
            let (settings, mut snapshot, saved) = self
                .settings
                .sync(|settings| inventory::merge(settings, &fetched));
            if saved {
                // A key's comment or socket may have changed: regenerate.
                self.generate(&settings);
            }
            self.annotate(&mut snapshot, &settings);
            snapshot
        };
        *lock(&self.live) = Live {
            fetched: Some(fetched),
            snapshot: Some(snapshot.clone()),
        };
        (self.emit)(AppEvent::Snapshot(&snapshot));
        snapshot
    }

    /// Apply `f` to a copy of the settings and save it (see
    /// [`SettingsStore::update`]), then regenerate the ssh files.
    fn update_settings(
        &self,
        f: impl FnOnce(&mut Settings) -> io::Result<()>,
    ) -> Result<(), String> {
        let settings = self.settings.update(f)?;
        self.generate_enabled.store(true, Ordering::Relaxed);
        self.generate(&settings);
        Ok(())
    }

    /// Write `~/.ssh/raptor-ssh/` from `settings`, recording any error for
    /// the UI. Callers hold the settings lock, so writes never interleave.
    fn generate(&self, settings: &Settings) {
        if !self.generate_enabled.load(Ordering::Relaxed) {
            return;
        }
        let Some(layout) = &self.layout else { return };
        let result = output::write(&output::render(settings, layout), layout);
        *lock(&self.output_error) = result
            .err()
            .map(|e| format!("Couldn't write {}: {e}", layout.display(&layout.dir)));
    }

    /// Fill in the parts of the snapshot that come from the generated files.
    fn annotate(&self, snapshot: &mut Snapshot, settings: &Settings) {
        let Some(layout) = &self.layout else {
            snapshot.output = OutputStatus {
                error: Some(
                    "Couldn't find your home folder, so no ssh files can be written.".into(),
                ),
                hide_include_prompt: settings.hide_include_prompt,
                ..Default::default()
            };
            return;
        };
        for view in &mut snapshot.keys {
            view.pub_path = view
                .config
                .as_ref()
                .map(|c| layout.display(&layout.pub_path(&c.file_stem())));
        }
        snapshot.output = OutputStatus {
            config_path: layout.display(&layout.config_path()),
            include_line: layout.include_line(),
            included: output::include_status(layout),
            error: lock(&self.output_error).clone(),
            hide_include_prompt: settings.hide_include_prompt,
        };
    }

    /// A key to configure: the saved copy if configured, else the live one
    /// (with the socket it's on).
    fn find_key(&self, fingerprint: &str) -> Option<(SshKey, Option<PathBuf>)> {
        if let Some(key) = self
            .settings
            .read(|s| s.key(fingerprint).map(|c| c.key.clone()))
        {
            return Some((key, None));
        }
        lock(&self.live)
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.keys)
            .find(|k| k.key.fingerprint == fingerprint)
            .map(|k| (k.key.clone(), k.sockets.first().map(|s| s.path.clone())))
    }
}

/// Lock, ignoring poisoning: a panic elsewhere shouldn't brick the app.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::temp_dir;
    use std::fs;

    #[test]
    fn recovered_settings_do_not_regenerate_until_first_change() {
        let home = temp_dir();
        let layout = Layout::new(home.clone());
        fs::create_dir_all(&layout.dir).unwrap();
        fs::write(layout.config_path(), "Host from-before-the-reset\n").unwrap();
        let settings_path = home.join("settings.json");
        fs::write(&settings_path, "{ not json").unwrap();

        let app = App::open(Ok(settings_path), Some(layout.clone()), Box::new(|_| {}));
        app.remerge();
        assert_eq!(
            fs::read_to_string(layout.config_path()).unwrap(),
            "Host from-before-the-reset\n"
        );

        app.set_hide_include_prompt(true).unwrap();
        let config = fs::read_to_string(layout.config_path()).unwrap();
        assert!(config.starts_with("# Generated by Raptor SSH"), "{config}");
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn snapshot_json_keeps_the_shape_the_frontend_reads() {
        let home = temp_dir();
        fs::create_dir_all(&home).unwrap();
        let settings_path = home.join("settings.json");
        fs::write(
            &settings_path,
            r#"{ "keys": [ {
                "key": { "algorithm": "ssh-ed25519", "public_key": "AAAA",
                         "fingerprint": "SHA256:a", "comment": null },
                "name": "Work GitHub", "host": "github-work"
            } ] }"#,
        )
        .unwrap();

        let app = App::open(
            Ok(settings_path),
            Some(Layout::new(home.clone())),
            Box::new(|_| {}),
        );
        app.show_unchecked();
        let json = serde_json::to_value(app.snapshot().unwrap()).unwrap();

        let key = &json["keys"][0];
        assert_eq!(key["key"]["fingerprint"], "SHA256:a");
        assert_eq!(key["config"]["name"], "Work GitHub");
        assert_eq!(key["pub_path"], "~/.ssh/raptor-ssh/keys/work-github.pub");
        assert_eq!(json["output"]["config_path"], "~/.ssh/raptor-ssh/config");
        assert_eq!(json["output"]["hide_include_prompt"], false);
        assert_eq!(json["include_env_socket"], true);
        assert_eq!(json["refreshed_at"], serde_json::Value::Null);
        let _ = fs::remove_dir_all(home);
    }
}
