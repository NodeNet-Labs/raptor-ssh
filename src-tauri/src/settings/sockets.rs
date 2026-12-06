//! Rules for the agent sockets in the settings: adding, renaming, moving,
//! enabling and removing them.

use std::path::Path;

use crate::settings::{Error, Settings, SocketEntry};
use raptor_agents::AgentSocket;

impl Settings {
    pub fn socket(&self, path: &Path) -> Option<&SocketEntry> {
        self.sockets.iter().find(|s| s.socket.path == path)
    }

    pub fn add_socket(&mut self, socket: AgentSocket) -> Result<(), Error> {
        validate_socket(&socket)?;
        if AgentSocket::is_builtin(&socket.path) {
            return Err(Error::BuiltinLocation(socket.path));
        }
        if self.socket(&socket.path).is_some() {
            return Err(Error::SocketExists(socket.path));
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
    /// the new path. Built-in sockets can only be renamed: a moved one would
    /// be added again the next time it is found online.
    pub fn update_socket(&mut self, path: &Path, socket: AgentSocket) -> Result<(), Error> {
        validate_socket(&socket)?;
        if socket.path != path {
            if AgentSocket::is_builtin(path) {
                return Err(Error::BuiltinNotMovable);
            }
            if AgentSocket::is_builtin(&socket.path) {
                return Err(Error::BuiltinLocation(socket.path));
            }
            if self.socket(&socket.path).is_some() {
                return Err(Error::SocketExists(socket.path));
            }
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

    pub fn set_socket_enabled(&mut self, path: &Path, enabled: bool) -> Result<(), Error> {
        self.socket_mut(path)?.enabled = enabled;
        Ok(())
    }

    /// Remove a custom socket. Built-in sockets can only be disabled, since a
    /// removed one would be added again the next time it is found online.
    /// Configured keys are kept; they show as offline unless seen elsewhere.
    pub fn remove_socket(&mut self, path: &Path) -> Result<(), Error> {
        if AgentSocket::is_builtin(path) {
            return Err(Error::BuiltinNotRemovable);
        }
        let index = self
            .sockets
            .iter()
            .position(|s| s.socket.path == path)
            .ok_or_else(|| Error::SocketNotFound(path.to_path_buf()))?;
        self.sockets.remove(index);
        Ok(())
    }

    /// Drop sockets that break the rules [`add_socket`](Self::add_socket)
    /// enforces, as a hand-edited file can. Returns why each was dropped.
    pub(super) fn drop_invalid_sockets(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        self.sockets
            .retain(|entry| match validate_socket(&entry.socket) {
                Ok(()) => true,
                Err(e) => {
                    dropped.push(format!("socket {:?}: {e}", entry.socket.name));
                    false
                }
            });
        dropped
    }

    fn socket_mut(&mut self, path: &Path) -> Result<&mut SocketEntry, Error> {
        self.sockets
            .iter_mut()
            .find(|s| s.socket.path == path)
            .ok_or_else(|| Error::SocketNotFound(path.to_path_buf()))
    }
}

fn validate_socket(socket: &AgentSocket) -> Result<(), Error> {
    if socket.name.trim().is_empty() {
        return Err(Error::Invalid("socket name must not be empty".into()));
    }
    if socket.name.chars().any(char::is_control) {
        return Err(Error::Invalid("socket name must be a single line".into()));
    }
    if !socket.path.is_absolute() {
        return Err(Error::Invalid("socket path must be absolute".into()));
    }
    // The path is written quoted into the ssh config.
    if socket
        .path
        .to_string_lossy()
        .contains(|c: char| c == '"' || c.is_control())
    {
        return Err(Error::Invalid(
            "socket path must not contain quotes or control characters".into(),
        ));
    }
    Ok(())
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
        assert!(matches!(e, Error::SocketExists(_)), "{e:?}");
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
        assert!(matches!(e, Error::SocketExists(_)), "{e:?}");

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
            assert!(matches!(e, Error::BuiltinNotRemovable), "{e:?}");
            s.set_socket_enabled(&path, false).unwrap();
        }
    }

    #[test]
    fn builtin_sockets_cannot_be_moved_or_shadowed() {
        let builtin = AgentSocket::defaults()
            .into_iter()
            .next()
            .expect("home dir");
        let mut s = sample();

        let mine = AgentSocket::new("Mine", &builtin.path);
        let e = s.add_socket(mine.clone()).unwrap_err();
        assert!(matches!(e, Error::BuiltinLocation(_)), "{e:?}");
        let e = s
            .update_socket(Path::new("/tmp/custom.sock"), mine)
            .unwrap_err();
        assert!(matches!(e, Error::BuiltinLocation(_)), "{e:?}");

        s.add_missing_sockets([builtin.clone()]);
        let renamed = AgentSocket::new("Renamed", &builtin.path);
        s.update_socket(&builtin.path, renamed).unwrap();
        let moved = AgentSocket::new("Renamed", "/tmp/moved.sock");
        let e = s.update_socket(&builtin.path, moved).unwrap_err();
        assert!(matches!(e, Error::BuiltinNotMovable), "{e:?}");
        assert!(s.socket(&builtin.path).is_some());
    }
}
