//! Persistent app settings: the agent sockets to check and the configured keys.
//!
//! Stored as JSON at `<config dir>/raptor-ssh/settings.json`. Keys that have
//! not been configured are never stored here; they only exist while an online
//! agent reports them.
//!
//! This file holds the stored types. The rest is split by concern:
//! - `file`: reading and writing `settings.json`.
//! - [`SettingsStore`]: the one in-memory copy, kept in step with the file.
//! - `sockets`: rules for editing the agent sockets.
//! - `keys`: rules for editing the configured keys.

mod file;
mod keys;
mod sockets;
mod store;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use raptor_agents::{AgentSocket, SshKey};

use file::LoadStatus;
pub use store::SettingsStore;

pub const CURRENT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// Stored as top-level fields of the file, next to `version`.
    #[serde(flatten)]
    pub prefs: Prefs,
    pub sockets: Vec<SocketEntry>,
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
    /// Check the agents whenever the window gains focus. Off by default:
    /// a locked password manager asks to be unlocked on every check.
    pub refresh_on_focus: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketEntry {
    #[serde(flatten)]
    pub socket: AgentSocket,
    #[serde(default = "default_true")]
    pub enabled: bool,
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

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            prefs: Prefs::default(),
            sockets: Vec::new(),
            keys: Vec::new(),
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            include_env_socket: true,
            hide_include_prompt: false,
            refresh_on_launch: true,
            refresh_on_focus: false,
        }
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
    #[error("built-in sockets can be disabled but not removed")]
    BuiltinNotRemovable,
    #[error("built-in sockets can be renamed but not moved")]
    BuiltinNotMovable,
    #[error("{} is a built-in location; it's added automatically once its app is running", .0.display())]
    BuiltinLocation(PathBuf),
    #[error("the name \"{name}\" is already used by \"{used_by}\"")]
    NameTaken { name: String, used_by: String },
    #[error("the host \"{host}\" is already used by \"{used_by}\"")]
    HostTaken { host: String, used_by: String },
    #[error("no configured key {0}")]
    KeyNotFound(String),
}

fn default_true() -> bool {
    true
}

/// Shared fixtures for the settings tests.
#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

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
}
