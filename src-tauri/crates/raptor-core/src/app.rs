//! The app's state and behaviour, independent of Tauri.
//!
//! Every method locks the one [`State`] for its whole run, so they never
//! interleave: a refresh holds it while the agents are checked, which the
//! agent timeout keeps short. Each returns the new [`AppView`]. Only
//! [`App::refresh`], the socket edits and turning the `$SSH_AUTH_SOCK` check
//! on or off contact an agent.

mod view;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::files::expand_tilde;
use crate::inventory::{self, Fetched, Inventory};
use crate::output::{self, IncludeOutcome, Layout};
use crate::settings::{self, KeyConfig, Prefs, Settings};
use raptor_agents::{AgentSocket, SshKey};

pub use view::AppView;

pub struct App {
    state: Mutex<State>,
    /// `None` when the settings can't be saved this session (see
    /// [`Settings::open`]). The ssh files aren't written either then: the
    /// settings in memory are defaults, and generating from them would
    /// empty them.
    save_path: Option<PathBuf>,
    /// Where the generated ssh files go; `None` if home is unknown.
    layout: Option<Layout>,
    /// A problem loading the settings file, to show once at startup.
    settings_warning: Option<String>,
}

struct State {
    settings: Settings,
    /// The last socket check, reused when only key settings change. `None`
    /// until the first check.
    fetched: Option<Fetched>,
}

impl App {
    pub fn open(settings_path: Option<PathBuf>, layout: Option<Layout>) -> Self {
        let opened = Settings::open(settings_path);
        Self {
            state: Mutex::new(State {
                settings: opened.settings,
                fetched: None,
            }),
            save_path: opened.save_path,
            layout,
            settings_warning: opened.warning,
        }
    }

    /// The current state, without contacting any agent.
    pub fn view(&self) -> AppView {
        let state = lock(&self.state);
        self.view_of(&state, None)
    }

    pub fn settings_warning(&self) -> Option<&str> {
        self.settings_warning.as_deref()
    }

    /// Check all sockets, update the saved keys from what they report and
    /// write the ssh files.
    pub fn refresh(&self) -> AppView {
        self.refresh_locked(&mut lock(&self.state))
    }

    // ---- edits ----
    //
    // Each saves the settings, writes the ssh files and returns the new view.
    // Socket edits check the agents again.

    /// `path` may start with `~/`.
    pub fn add_socket(&self, name: &str, path: &str) -> Result<AppView, String> {
        let socket = AgentSocket::new(name.trim(), expand_tilde(path));
        let mut state = lock(&self.state);
        self.save_edit(&mut state, |s| s.add_socket(socket))?;
        Ok(self.refresh_locked(&mut state))
    }

    pub fn remove_socket(&self, path: &Path) -> Result<AppView, String> {
        let mut state = lock(&self.state);
        self.save_edit(&mut state, |s| s.remove_socket(path))?;
        Ok(self.refresh_locked(&mut state))
    }

    /// Create or update a key's settings. An unconfigured key must currently
    /// be online (it only exists in the live view).
    pub fn configure_key(&self, fingerprint: &str, config: KeyConfig) -> Result<AppView, String> {
        let mut state = lock(&self.state);
        let (key, last_socket) = state
            .find_key(fingerprint)
            .ok_or("This key isn't available anymore. Is its password manager still running?")?;
        self.save_edit(&mut state, |s| s.configure_key(key, last_socket, config))?;
        Ok(self.write_files(&state))
    }

    /// Forget a key's settings. If its agent is offline, it disappears.
    pub fn unconfigure_key(&self, fingerprint: &str) -> Result<AppView, String> {
        let mut state = lock(&self.state);
        self.save_edit(&mut state, |s| s.unconfigure_key(fingerprint))?;
        Ok(self.write_files(&state))
    }

    /// Replace the app's options. Turning the `$SSH_AUTH_SOCK` check on or
    /// off changes which agents are listed, so that checks them again.
    pub fn set_prefs(&self, prefs: Prefs) -> Result<AppView, String> {
        let mut state = lock(&self.state);
        let env_socket_changed =
            state.settings.prefs.include_env_socket != prefs.include_env_socket;
        self.save_edit(&mut state, |s| {
            s.prefs = prefs;
            Ok(())
        })?;
        Ok(if env_socket_changed {
            self.refresh_locked(&mut state)
        } else {
            self.write_files(&state)
        })
    }

    /// Add the Include line to the top of `~/.ssh/config`, after backing it up.
    pub fn add_include(&self) -> Result<(IncludeOutcome, AppView), String> {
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
        Ok((outcome, self.view()))
    }

    // ---- internals ----

    fn refresh_locked(&self, state: &mut State) -> AppView {
        let fetched = inventory::fetch_all(inventory::current_targets(&state.settings));
        let changed = inventory::update(&mut state.settings, &fetched);
        state.fetched = Some(fetched);
        let save_error = if changed {
            self.save(&state.settings).err()
        } else {
            None
        };
        let output_error = self.generate(&state.settings);
        // The UI shows one error; a failed save matters more.
        self.view_of(state, save_error.or(output_error))
    }

    /// Apply `edit` to a copy of the settings and save it; the settings in
    /// memory only change if both succeed.
    fn save_edit(
        &self,
        state: &mut State,
        edit: impl FnOnce(&mut Settings) -> Result<(), settings::Error>,
    ) -> Result<(), String> {
        let mut next = state.settings.clone();
        edit(&mut next).map_err(|e| e.to_string())?;
        self.save(&next)?;
        state.settings = next;
        Ok(())
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        let Some(path) = &self.save_path else {
            // Saving is only off when there is a warning saying why.
            return Err(self.settings_warning.clone().unwrap_or_default());
        };
        settings
            .save(path)
            .map_err(|e| format!("Couldn't save settings: {e}"))
    }

    /// Write the ssh files and return the view, with any error writing them.
    fn write_files(&self, state: &State) -> AppView {
        let output_error = self.generate(&state.settings);
        self.view_of(state, output_error)
    }

    /// Write `~/.ssh/raptor-ssh/` from `settings`. Unchanged files are left
    /// alone, so this is cheap to call after every change.
    fn generate(&self, settings: &Settings) -> Option<String> {
        // Without a save path the settings may be defaults standing in for
        // an unreadable file.
        let (Some(_), Some(layout)) = (&self.save_path, &self.layout) else {
            return None;
        };
        output::write(&output::render(settings, layout), layout)
            .err()
            .map(|e| format!("Couldn't write {}: {e}", layout.display(&layout.dir)))
    }

    fn view_of(&self, state: &State, error: Option<String>) -> AppView {
        view::build(
            &state.settings,
            state.inventory(),
            self.layout.as_ref(),
            error,
        )
    }
}

impl State {
    fn inventory(&self) -> Inventory {
        let targets = inventory::current_targets(&self.settings);
        inventory::view(&self.settings, &targets, self.fetched.as_ref())
    }

    /// A key to configure: the saved copy if configured, else the live one
    /// (with the socket it's on).
    fn find_key(&self, fingerprint: &str) -> Option<(SshKey, Option<PathBuf>)> {
        if let Some(configured) = self.settings.key(fingerprint) {
            return Some((configured.key.clone(), None));
        }
        self.inventory()
            .keys
            .into_iter()
            .find(|k| k.key.fingerprint == fingerprint)
            .map(|k| (k.key, k.sockets.first().map(|s| s.path.clone())))
    }
}

/// Lock, ignoring poisoning: a panic elsewhere shouldn't brick the app.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn unloadable_settings_leave_both_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let layout = Layout::new(home.clone());
        fs::create_dir_all(&layout.dir).unwrap();
        fs::write(layout.config_path(), "Host from-before\n").unwrap();
        // A directory can't be read as a file, but isn't missing either.
        let settings_path = home.join("settings.json");
        fs::create_dir(&settings_path).unwrap();

        let app = App::open(Some(settings_path.clone()), Some(layout.clone()));
        assert!(app.settings_warning().is_some());
        assert!(app.set_prefs(Prefs::default()).is_err());
        assert!(settings_path.is_dir());
        assert_eq!(
            fs::read_to_string(layout.config_path()).unwrap(),
            "Host from-before\n"
        );
    }

    #[test]
    fn failed_save_leaves_the_settings_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let settings_path = home.join("settings.json");
        let app = App::open(Some(settings_path.clone()), Some(Layout::new(home)));

        // A directory where the file should be makes the save fail.
        fs::create_dir(&settings_path).unwrap();
        assert!(app.add_socket("Mine", "/tmp/mine.sock").is_err());
        let paths: Vec<_> = app.view().sockets.into_iter().map(|s| s.path).collect();
        assert!(
            !paths.contains(&PathBuf::from("/tmp/mine.sock")),
            "{paths:?}"
        );
    }

    #[test]
    fn view_json_keeps_the_shape_the_frontend_reads() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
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

        let app = App::open(Some(settings_path), Some(Layout::new(home.clone())));
        let json = serde_json::to_value(app.view()).unwrap();

        let key = &json["keys"][0];
        assert_eq!(key["key"]["fingerprint"], "SHA256:a");
        assert_eq!(key["config"]["name"], "Work GitHub");
        assert_eq!(key["pub_path"], "~/.ssh/raptor-ssh/keys/work-github.pub");
        assert_eq!(json["output"]["config_path"], "~/.ssh/raptor-ssh/config");
        assert_eq!(json["prefs"]["hide_include_prompt"], false);
        assert_eq!(json["prefs"]["include_env_socket"], true);
        assert_eq!(json["refreshed_at"], serde_json::Value::Null);
    }
}
