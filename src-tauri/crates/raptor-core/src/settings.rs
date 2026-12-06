//! Persistent app settings: the custom agent sockets and the configured keys.
//!
//! Stored as JSON at `<config dir>/raptor-ssh/settings.json`. Keys that have
//! not been configured are never stored here; they only exist while an online
//! agent reports them.
//!
//! This file holds the stored types and reading and writing them. The edit
//! rules are split by concern:
//! - `sockets`: rules for editing the custom agent sockets.
//! - `keys`: rules for editing the configured keys.

mod keys;
mod sockets;

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::files::SettingsFile;
use raptor_agents::{AgentSocket, SshKey};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip)]
    file: SettingsFile,
    /// Stored as top-level fields of the file.
    #[serde(flatten)]
    pub prefs: Prefs,
    /// Custom sockets only: the built-in locations are always checked.
    pub sockets: Vec<AgentSocket>,
    pub keys: Vec<ConfiguredKey>,
}

/// The app's own options, as shown in its settings. Sent to the UI as is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Also check `$SSH_AUTH_SOCK` (never persisted as a socket entry).
    pub include_env_socket: bool,
    /// Don't offer to add the `Include` line after saving a key.
    pub hide_include_prompt: bool,
    /// Check the agents when the app starts. When off, the app opens with
    /// the saved keys and no agent is contacted until the user refreshes.
    pub refresh_on_launch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguredKey {
    /// Copy of the key as last seen, so offline keys can still be shown and
    /// their `.pub` files written.
    pub key: SshKey,
    /// Path of the socket the key was last seen on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_socket: Option<PathBuf>,
    #[serde(flatten)]
    pub config: KeyConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyConfig {
    /// Display name; its kebab-case form names the `.pub` file.
    pub name: String,
    /// The `Host` alias in the generated ssh config.
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Any other ssh_config options, written one per line in key order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            include_env_socket: true,
            hide_include_prompt: false,
            refresh_on_launch: true,
        }
    }
}

impl Settings {
    /// `<config dir>/raptor-ssh/settings.json`; `None` if there is no config dir.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("raptor-ssh").join("settings.json"))
    }

    /// Load the settings from `path`, with a warning for the user if they had
    /// to be reset. Fails only if the file can't be read and can't be moved
    /// aside either.
    pub fn open(path: PathBuf) -> Result<(Self, Option<String>), String> {
        Self::load(SettingsFile::new(path.clone()))
            .map_err(|e| format!("Couldn't load settings from {}: {e}", path.display()))
    }

    /// A missing file gives the defaults. A file that can't be read or won't
    /// parse is backed up so the defaults can be saved in its place without
    /// losing it.
    fn load(file: SettingsFile) -> io::Result<(Self, Option<String>)> {
        let parsed = match file.read() {
            Ok(Some(bytes)) => serde_json::from_slice::<Self>(&bytes).map_err(|e| e.to_string()),
            Ok(None) => return Ok((Self::empty(file), None)),
            Err(e) => Err(e.to_string()),
        };
        match parsed {
            Ok(mut settings) => {
                // Older versions saved the built-in locations they had found.
                settings
                    .sockets
                    .retain(|s| !AgentSocket::is_builtin(&s.path));
                Ok((Self { file, ..settings }, None))
            }
            Err(e) => {
                let backup = file.backup()?;
                let warning = format!(
                    "Your settings file couldn't be read ({e}). It was moved to {} and your \
                     settings were reset.",
                    backup.display()
                );
                Ok((Self::empty(file), Some(warning)))
            }
        }
    }

    /// The defaults, to be saved to `file`.
    fn empty(file: SettingsFile) -> Self {
        Self {
            file,
            ..Self::default()
        }
    }

    /// Write the file, unless it already holds exactly these settings.
    pub fn save(&self) -> Result<(), String> {
        let mut json = serde_json::to_vec_pretty(self).expect("settings serialize to JSON");
        json.push(b'\n');
        self.file
            .save(&json)
            .map_err(|e| format!("Couldn't save settings: {e}"))
    }
}

/// Why an edit to the settings was refused. The messages are shown to the user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("a socket at {} already exists", .0.display())]
    SocketExists(PathBuf),
    #[error("no socket at {}", .0.display())]
    SocketNotFound(PathBuf),
    #[error("{} is a built-in location; it's always checked", .0.display())]
    BuiltinLocation(PathBuf),
    #[error("the name \"{name}\" is already used by \"{used_by}\"")]
    NameTaken { name: String, used_by: String },
    #[error("the host \"{host}\" is already used by \"{used_by}\"")]
    HostTaken { host: String, used_by: String },
    #[error("no configured key {0}")]
    KeyNotFound(String),
}

/// Shared fixtures for the core tests.
#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    use raptor_agents::inventory::{FetchOutcome, Fetched, SocketKind, Target};
    use std::time::{Duration, UNIX_EPOCH};

    pub fn key(fp: &str, comment: Option<&str>) -> SshKey {
        SshKey {
            algorithm: "ssh-ed25519".into(),
            public_key: format!("AAAA{fp}"),
            fingerprint: format!("SHA256:{fp}"),
            comment: comment.map(Into::into),
        }
    }

    pub fn config(name: &str, host: &str) -> KeyConfig {
        KeyConfig {
            name: name.into(),
            host: host.into(),
            ..Default::default()
        }
    }

    /// One custom socket and one fully configured key last seen on it.
    pub fn sample() -> Settings {
        let mut s = Settings::default();
        s.add_socket(AgentSocket::new("Custom", "/tmp/custom.sock"))
            .unwrap();
        let mut cfg = config("Work GitHub", "github-work");
        cfg.hostname = Some("github.com".into());
        cfg.port = Some(22);
        cfg.user = Some("git".into());
        cfg.options.insert("ForwardAgent".into(), "yes".into());
        s.configure_key(key("a", None), Some("/tmp/custom.sock".into()), cfg)
            .unwrap();
        s
    }

    pub fn sock(name: &str, path: &str) -> AgentSocket {
        AgentSocket::new(name, path)
    }

    pub fn result(
        socket: AgentSocket,
        kind: SocketKind,
        outcome: FetchOutcome,
    ) -> (Target, FetchOutcome) {
        (Target { socket, kind }, outcome)
    }

    pub fn fetched(results: Vec<(Target, FetchOutcome)>) -> Fetched {
        Fetched {
            results,
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        }
    }

    pub fn settings_with(sockets: &[AgentSocket]) -> Settings {
        let mut s = Settings::default();
        for socket in sockets {
            s.add_socket(socket.clone()).unwrap();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::{self, config, sample};
    use super::*;
    use crate::files::with_suffix;
    use std::fs;

    #[test]
    fn missing_file_gives_defaults_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (settings, warning) = Settings::open(path.clone()).unwrap();
        assert_eq!(settings, Settings::empty(SettingsFile::new(path.clone())));
        assert_eq!(warning, None);
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");
        let mut settings = sample();
        settings.file = SettingsFile::new(path.clone());
        settings.save().unwrap();

        assert!(!with_suffix(&path, ".tmp").exists());
        let (loaded, warning) = Settings::open(path).unwrap();
        assert_eq!(warning, None);
        assert_eq!(loaded, settings);
    }

    #[test]
    fn json_shape_is_flat_and_skips_empty_fields() {
        let json = serde_json::to_value(sample()).unwrap();
        assert_eq!(json["refresh_on_launch"], true);
        let socket = &json["sockets"][0];
        assert_eq!(socket["name"], "Custom");

        let key = &json["keys"][0];
        assert_eq!(key["name"], "Work GitHub");
        assert_eq!(key["port"], 22);
        assert_eq!(key["options"]["ForwardAgent"], "yes");
        assert_eq!(key["key"]["fingerprint"], "SHA256:a");

        let mut bare = Settings::default();
        bare.configure_key(testutil::key("b", Some("c")), None, config("Bare", "bare"))
            .unwrap();
        let key = &serde_json::to_value(bare).unwrap()["keys"][0];
        for absent in ["hostname", "port", "user", "options", "last_socket"] {
            assert!(key.get(absent).is_none(), "{absent} should be skipped");
        }
    }

    #[test]
    fn missing_fields_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            r#"{ "sockets": [ { "name": "X", "path": "/tmp/x.sock" } ] }"#,
        )
        .unwrap();

        let (settings, warning) = Settings::open(path).unwrap();
        assert_eq!(warning, None);
        assert!(settings.prefs.include_env_socket);
        assert!(settings.prefs.refresh_on_launch);
        assert_eq!(settings.sockets[0].name, "X");
    }

    #[test]
    fn saved_builtin_locations_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let builtin = AgentSocket::defaults()
            .into_iter()
            .next()
            .expect("home dir");
        let contents = serde_json::json!({ "sockets": [
            { "name": "Renamed built-in", "path": builtin.path, "enabled": false },
            { "name": "Custom", "path": "/tmp/custom.sock", "enabled": true },
        ] });
        fs::write(&path, contents.to_string()).unwrap();

        let (settings, _) = Settings::open(path).unwrap();
        assert_eq!(
            settings.sockets,
            [AgentSocket::new("Custom", "/tmp/custom.sock")]
        );
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        // Invalid JSON, and valid JSON with the wrong types.
        for contents in ["{ not json", r#"{ "sockets": "nope" }"#] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            fs::write(&path, contents).unwrap();

            let (settings, warning) = Settings::open(path.clone()).unwrap();
            assert_eq!(
                settings,
                Settings::empty(SettingsFile::new(path.clone())),
                "{contents:?}"
            );
            assert!(warning.is_some(), "{contents:?}");
            assert!(!path.exists(), "{contents:?}");
            let backup = fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap();
            assert!(
                backup
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.bak-"),
                "{backup:?}"
            );
            assert_eq!(fs::read_to_string(backup.path()).unwrap(), contents);
        }
    }

    #[test]
    fn unreadable_file_that_cannot_be_moved_is_an_error() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();

        let opened = Settings::open(path);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(opened.is_err());
    }
}
