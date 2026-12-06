//! Rules for the agent sockets in the settings: adding, renaming, moving,
//! enabling and removing them, plus the built-in locations and
//! `$SSH_AUTH_SOCK`.

use std::io;
use std::path::{Path, PathBuf};

use crate::settings::{AgentSocket, Settings, SocketEntry, err};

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

#[cfg(not(target_os = "macos"))]
const DEFAULT_PATHS: &[(&str, &str)] = &[
    ("1Password", ".1password/agent.sock"),
    ("Bitwarden", ".bitwarden-ssh-agent.sock"),
];

impl AgentSocket {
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

impl Settings {
    pub fn socket(&self, path: &Path) -> Option<&SocketEntry> {
        self.sockets.iter().find(|s| s.socket.path == path)
    }

    pub fn add_socket(&mut self, socket: AgentSocket) -> io::Result<()> {
        validate_socket(&socket)?;
        if self.socket(&socket.path).is_some() {
            return Err(err(
                io::ErrorKind::AlreadyExists,
                format!("a socket at {} already exists", socket.path.display()),
            ));
        }
        self.sockets.push(SocketEntry {
            socket,
            enabled: true,
        });
        Ok(())
    }

    /// Add any of `sockets` whose path is not already listed (enabled or not).
    /// Returns whether anything was added.
    pub fn add_missing_sockets(&mut self, sockets: impl IntoIterator<Item = AgentSocket>) -> bool {
        let mut changed = false;
        for socket in sockets {
            if self.socket(&socket.path).is_none() {
                self.sockets.push(SocketEntry {
                    socket,
                    enabled: true,
                });
                changed = true;
            }
        }
        changed
    }

    /// Rename and/or move the socket at `path`. Keys last seen on it follow
    /// the new path.
    pub fn update_socket(&mut self, path: &Path, socket: AgentSocket) -> io::Result<()> {
        validate_socket(&socket)?;
        if socket.path != path && self.socket(&socket.path).is_some() {
            return Err(err(
                io::ErrorKind::AlreadyExists,
                format!("a socket at {} already exists", socket.path.display()),
            ));
        }
        let entry = self.socket_mut(path)?;
        let new_path = socket.path.clone();
        entry.socket = socket;

        if new_path != path {
            for key in &mut self.keys {
                if key.last_socket.as_deref() == Some(path) {
                    key.last_socket = Some(new_path.clone());
                }
            }
        }
        Ok(())
    }

    pub fn set_socket_enabled(&mut self, path: &Path, enabled: bool) -> io::Result<()> {
        self.socket_mut(path)?.enabled = enabled;
        Ok(())
    }

    /// Remove a custom socket. Built-in sockets can only be disabled, since a
    /// removed one would be added again the next time it is found online.
    /// Configured keys are kept; they show as offline unless seen elsewhere.
    pub fn remove_socket(&mut self, path: &Path) -> io::Result<SocketEntry> {
        if AgentSocket::is_builtin(path) {
            return Err(err(
                io::ErrorKind::InvalidInput,
                "built-in sockets can be disabled but not removed",
            ));
        }
        let index = self
            .sockets
            .iter()
            .position(|s| s.socket.path == path)
            .ok_or_else(|| socket_not_found(path))?;
        Ok(self.sockets.remove(index))
    }

    fn socket_mut(&mut self, path: &Path) -> io::Result<&mut SocketEntry> {
        self.sockets
            .iter_mut()
            .find(|s| s.socket.path == path)
            .ok_or_else(|| socket_not_found(path))
    }
}

/// A socket path as typed by the user: trimmed, with a leading `~` or `~/`
/// meaning the home directory.
pub fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim();
    let home = dirs::home_dir();
    match (path, home) {
        ("~", Some(home)) => home,
        (p, Some(home)) if p.starts_with("~/") => home.join(&p[2..]),
        (p, _) => PathBuf::from(p),
    }
}

fn validate_socket(socket: &AgentSocket) -> io::Result<()> {
    if socket.name.trim().is_empty() {
        return Err(err(
            io::ErrorKind::InvalidInput,
            "socket name must not be empty",
        ));
    }
    if !socket.path.is_absolute() {
        return Err(err(
            io::ErrorKind::InvalidInput,
            "socket path must be absolute",
        ));
    }
    Ok(())
}

fn socket_not_found(path: &Path) -> io::Error {
    err(
        io::ErrorKind::NotFound,
        format!("no socket at {}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::sample;

    #[test]
    fn socket_paths_are_unique() {
        let mut s = sample();
        let e = s
            .add_socket(AgentSocket::new("Again", "/tmp/custom.sock"))
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(
            s.add_socket(AgentSocket::new("Relative", "custom.sock"))
                .is_err()
        );
        assert!(
            s.add_socket(AgentSocket::new(" ", "/tmp/other.sock"))
                .is_err()
        );
    }

    #[test]
    fn add_missing_sockets_only_adds_new_paths() {
        let mut s = sample();
        s.set_socket_enabled(Path::new("/tmp/custom.sock"), false)
            .unwrap();

        let changed = s.add_missing_sockets([
            AgentSocket::new("Custom again", "/tmp/custom.sock"),
            AgentSocket::new("New", "/tmp/new.sock"),
        ]);
        assert!(changed);
        assert_eq!(s.sockets.len(), 2);
        // The disabled entry stays disabled and keeps its name.
        assert_eq!(s.sockets[0].socket.name, "Custom");
        assert!(!s.sockets[0].enabled);

        assert!(!s.add_missing_sockets([AgentSocket::new("New", "/tmp/new.sock")]));
    }

    #[test]
    fn moving_a_socket_updates_keys_last_seen_there() {
        let mut s = sample();
        s.add_socket(AgentSocket::new("Other", "/tmp/other.sock"))
            .unwrap();

        let e = s
            .update_socket(
                Path::new("/tmp/custom.sock"),
                AgentSocket::new("X", "/tmp/other.sock"),
            )
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);

        s.update_socket(
            Path::new("/tmp/custom.sock"),
            AgentSocket::new("Renamed", "/tmp/moved.sock"),
        )
        .unwrap();
        assert_eq!(s.sockets[0].socket.name, "Renamed");
        assert_eq!(
            s.keys[0].last_socket.as_deref(),
            Some(Path::new("/tmp/moved.sock"))
        );
    }

    #[test]
    fn custom_sockets_can_be_removed_but_defaults_cannot() {
        let mut s = sample();
        s.remove_socket(Path::new("/tmp/custom.sock")).unwrap();
        assert!(s.sockets.is_empty());
        assert_eq!(s.keys.len(), 1, "configured keys survive socket removal");
        assert!(s.remove_socket(Path::new("/tmp/custom.sock")).is_err());

        if let Some(default) = AgentSocket::defaults().into_iter().next() {
            let path = default.path.clone();
            s.add_missing_sockets([default]);
            let e = s.remove_socket(&path).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
            s.set_socket_enabled(&path, false).unwrap();
        }
    }

    #[test]
    fn tilde_expansion() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(
            expand_tilde(" ~/.ssh/agent.sock "),
            home.join(".ssh/agent.sock")
        );
        assert_eq!(expand_tilde("/abs/~/x"), PathBuf::from("/abs/~/x"));
        assert_eq!(expand_tilde("~other/x"), PathBuf::from("~other/x"));
    }
}
