//! The app's state and the actions the UI calls. Actions run one at a time;
//! each one that changes settings saves them and rebuilds the generated
//! files at once, so there is nothing to apply later.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde::Serialize;

use crate::agent::{self, PublicKey};
use crate::discovery::{self, Candidate, Source};
use crate::settings::{self, Host, Key, Settings};
use crate::sshconfig;

const AGENT_TIMEOUT: Duration = Duration::from_secs(2);

/// Everything the UI shows.
#[derive(Debug, Clone, Serialize)]
pub struct State {
    pub settings: Settings,
    /// From the last scan; never saved.
    pub sockets: Vec<Socket>,
    pub include_line: String,
    pub include_installed: bool,
    /// Set when the settings file can't be used. Every action is refused
    /// until the user fixes or deletes it, so it is never overwritten.
    pub settings_error: Option<String>,
    /// Why the last action failed.
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Socket {
    pub path: PathBuf,
    pub label: String,
    pub keys: Vec<PublicKey>,
    /// Why the agent couldn't be asked for its keys.
    pub error: Option<String>,
    pub source: Source,
}

pub struct App {
    settings_path: PathBuf,
    home: PathBuf,
    env: HashMap<String, String>,
    state: Mutex<State>,
}

impl App {
    /// A settings file that can't be loaded sets `settings_error`, and every
    /// action is refused from then on.
    pub fn open(settings_path: PathBuf, home: PathBuf, env: HashMap<String, String>) -> Self {
        let (settings, settings_error) = match settings::load(&settings_path) {
            Ok(settings) => (settings, None),
            Err(e) => {
                let message = format!(
                    "Raptor SSH can't use its settings file {}: {e}. Fix or delete the file, \
                     then reopen the app.",
                    settings_path.display()
                );
                (Settings::default(), Some(message))
            }
        };
        let (include_line, include_installed) = include_status(&home, &settings);
        let state = State {
            settings,
            sockets: Vec::new(),
            include_line,
            include_installed,
            settings_error,
            last_error: None,
        };
        Self {
            settings_path,
            home,
            env,
            state: Mutex::new(state),
        }
    }

    pub fn scan(&self) -> State {
        self.act(|state| {
            let extra_paths: Vec<PathBuf> = state
                .settings
                .extra_socket_paths
                .iter()
                .map(|path| self.expand_home(path))
                .collect();
            let candidates = discovery::discover(&self.env, &self.home, &extra_paths);
            // A socket file often outlives its agent (an app that was quit, an
            // old ssh-agent), so unreachable built-in ones are left out.
            state.sockets = check_sockets(candidates)
                .into_iter()
                .filter(|socket| socket.error.is_none() || socket.source == Source::UserAdded)
                .collect();
            (state.include_line, state.include_installed) =
                include_status(&self.home, &state.settings);
            Ok(())
        })
    }

    /// Saves a key found by the last scan, or renames a saved one.
    pub fn save_key(&self, fingerprint: &str, name: &str) -> State {
        self.change(|settings, sockets| {
            let name = name.trim();
            if name.is_empty() {
                return Err("A key needs a name.".to_string());
            }
            if let Some(key) = settings
                .keys
                .iter_mut()
                .find(|key| key.fingerprint == fingerprint)
            {
                key.name = name.to_string();
                return Ok(());
            }
            let found = sockets
                .iter()
                .flat_map(|socket| &socket.keys)
                .find(|key| key.fingerprint == fingerprint)
                .ok_or("That key isn't in any agent anymore. Scan again, then retry.")?;
            settings.keys.push(Key {
                fingerprint: fingerprint.to_string(),
                name: name.to_string(),
                public_key: public_key_line(found),
            });
            Ok(())
        })
    }

    pub fn remove_key(&self, fingerprint: &str) -> State {
        self.change(|settings, _| {
            let user = settings
                .hosts
                .iter()
                .find(|host| host.key_fingerprint == fingerprint);
            if let Some(host) = user {
                return Err(format!(
                    "Host “{}” uses this key. Remove the host first.",
                    host.alias
                ));
            }
            settings.keys.retain(|key| key.fingerprint != fingerprint);
            Ok(())
        })
    }

    /// Adds `host`, or replaces the host called `replacing` (its alias may
    /// change).
    pub fn put_host(&self, replacing: Option<&str>, host: Host) -> State {
        self.change(|settings, _| {
            if let Some(alias) = replacing {
                settings.hosts.retain(|existing| existing.alias != alias);
            }
            settings.hosts.push(host);
            Ok(())
        })
    }

    pub fn remove_host(&self, alias: &str) -> State {
        self.change(|settings, _| {
            settings.hosts.retain(|host| host.alias != alias);
            Ok(())
        })
    }

    pub fn set_extra_socket_paths(&self, paths: Vec<String>) -> State {
        self.change(|settings, _| {
            settings.extra_socket_paths = paths;
            Ok(())
        })
    }

    pub fn install_include(&self) -> State {
        self.act(|state| {
            let main_config = self.home.join(".ssh/config");
            sshconfig::ensure_include(&main_config, &include_path(&state.settings)).map_err(
                |e| {
                    format!(
                        "Couldn't add the Include line to {}: {e}.",
                        main_config.display()
                    )
                },
            )?;
            state.include_installed = true;
            Ok(())
        })
    }

    /// Applies `edit` to a copy of the settings and checks the result by
    /// rendering it. Only once the settings are saved does the copy become
    /// the state. The generated files are written last: if that fails the
    /// settings stay saved, as the next change writes the files again.
    fn change(&self, edit: impl FnOnce(&mut Settings, &[Socket]) -> Result<(), String>) -> State {
        self.act(|state| {
            let mut settings = state.settings.clone();
            edit(&mut settings, &state.sockets)?;
            let output = sshconfig::render(&settings).map_err(|e| e.to_string())?;
            settings::save(&self.settings_path, &settings).map_err(|e| {
                format!(
                    "Couldn't save your settings to {}: {e}.",
                    self.settings_path.display()
                )
            })?;
            state.settings = settings;

            let output_dir = self.expand_home(&state.settings.output_dir);
            sshconfig::write(&output_dir, &output).map_err(|e| {
                format!(
                    "Your settings were saved, but the ssh files in {} couldn't be written: {e}.",
                    output_dir.display()
                )
            })
        })
    }

    /// Runs one action with the state locked, and returns a copy of the
    /// result. Refuses every action while the settings file is unusable.
    fn act(&self, action: impl FnOnce(&mut State) -> Result<(), String>) -> State {
        let mut state = self.state.lock().expect("an earlier action panicked");
        state.last_error = None;
        if state.settings_error.is_none()
            && let Err(message) = action(&mut state)
        {
            state.last_error = Some(message);
        }
        state.clone()
    }

    fn expand_home(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(path),
        }
    }
}

/// Asks every agent at once, so a few hung ones cost one timeout, not one each.
fn check_sockets(candidates: Vec<Candidate>) -> Vec<Socket> {
    thread::scope(|scope| {
        let checks: Vec<_> = candidates
            .into_iter()
            .map(|candidate| scope.spawn(move || check_socket(candidate)))
            .collect();
        checks
            .into_iter()
            .map(|check| check.join().expect("checking a socket panicked"))
            .collect()
    })
}

fn check_socket(candidate: Candidate) -> Socket {
    let (keys, error) = match agent::list_keys(&candidate.path, AGENT_TIMEOUT) {
        Ok(keys) => (keys, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    Socket {
        path: candidate.path,
        label: candidate.label,
        keys,
        error,
        source: candidate.source,
    }
}

fn include_path(settings: &Settings) -> String {
    format!("{}/config", settings.output_dir)
}

/// The Include line for `settings`, and whether `~/.ssh/config` has it.
fn include_status(home: &Path, settings: &Settings) -> (String, bool) {
    let include_path = include_path(settings);
    let main_config = home.join(".ssh/config");
    let installed = sshconfig::is_included(&main_config, &include_path).unwrap_or(false);
    (sshconfig::include_line(&include_path), installed)
}

/// The key's `.pub` line. Agent comments are untrusted, so control
/// characters are dropped before the line goes into a file.
fn public_key_line(key: &PublicKey) -> String {
    let comment: String = key.comment.chars().filter(|c| !c.is_control()).collect();
    let line = format!("{} {} {comment}", key.key_type, key.base64);
    line.trim_end().to_string()
}
