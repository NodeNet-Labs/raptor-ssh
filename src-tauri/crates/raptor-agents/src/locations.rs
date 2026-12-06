//! Where SSH agents listen: a named socket, and the built-in locations
//! password managers use on this OS.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A named SSH agent socket (usually a password manager).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSocket {
    pub name: String,
    pub path: PathBuf,
}

/// Built-in agent socket locations, relative to the home directory.
#[cfg(target_os = "macos")]
const DEFAULT_PATHS: &[(&str, &str)] = &[
    (
        "1Password",
        "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock",
    ),
    // Direct download.
    ("Bitwarden", ".bitwarden-ssh-agent.sock"),
    // Mac App Store build: sandboxed, so the socket lives in its container.
    (
        "Bitwarden (App Store)",
        "Library/Containers/com.bitwarden.desktop/Data/.bitwarden-ssh-agent.sock",
    ),
    ("Proton Pass", ".ssh/proton-pass-ssh-agent.sock"),
    (
        "Secretive",
        "Library/Containers/com.maxgoedjen.Secretive.SecretAgent/Data/socket.ssh",
    ),
];

#[cfg(all(unix, not(target_os = "macos")))]
const DEFAULT_PATHS: &[(&str, &str)] = &[
    ("1Password", ".1password/agent.sock"),
    ("Bitwarden", ".bitwarden-ssh-agent.sock"),
];

/// Bitwarden, 1Password and Proton Pass all serve the Windows OpenSSH
/// agent's pipe (with that service turned off), so there is one location and
/// no telling which of them is answering. An absolute path: joining it to the
/// home directory leaves it as is.
#[cfg(windows)]
const DEFAULT_PATHS: &[(&str, &str)] = &[("SSH agent pipe", r"\\.\pipe\openssh-ssh-agent")];

impl AgentSocket {
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
        }
    }

    /// Built-in socket locations for this OS. Used to seed settings; not every
    /// entry will exist on a given machine. Empty if the home dir is unknown.
    pub fn defaults() -> Vec<Self> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        DEFAULT_PATHS
            .iter()
            .map(|(name, rel)| Self::new(*name, home.join(rel)))
            .collect()
    }

    /// Whether this socket can be added by the user; the error says why not.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() {
            return Err("socket name must not be empty");
        }
        if self.name.chars().any(char::is_control) {
            return Err("socket name must be a single line");
        }
        if !self.path.is_absolute() {
            return Err("socket path must be absolute");
        }
        // The path is written quoted into the ssh config.
        if self
            .path
            .to_string_lossy()
            .contains(|c: char| c == '"' || c.is_control())
        {
            return Err("socket path must not contain quotes or control characters");
        }
        Ok(())
    }

    /// Whether `path` is one of this OS's built-in locations.
    pub fn is_builtin(path: &Path) -> bool {
        Self::defaults().iter().any(|d| d.path == path)
    }

    /// The socket named by `$SSH_AUTH_SOCK`, if set.
    ///
    /// Not part of [`defaults`](Self::defaults) and should not be persisted:
    /// on macOS this path is randomised per login session.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os("SSH_AUTH_SOCK").filter(|p| !p.is_empty())?;
        Some(Self::new("SSH_AUTH_SOCK", path))
    }
}
