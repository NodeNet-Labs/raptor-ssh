//! Rules for the custom agent sockets in the settings. Built-in locations
//! are never stored: they are checked on every refresh.

use std::path::Path;

use crate::settings::{Error, Settings};
use raptor_agents::AgentSocket;

impl Settings {
    fn socket(&self, path: &Path) -> Option<&AgentSocket> {
        self.sockets.iter().find(|s| s.path == path)
    }

    /// Whether `path` is a socket the app checks on every refresh: a
    /// built-in location or a custom socket. `$SSH_AUTH_SOCK` is not.
    pub fn is_known_socket(&self, path: &Path) -> bool {
        AgentSocket::is_builtin(path) || self.socket(path).is_some()
    }

    pub fn add_socket(&mut self, socket: AgentSocket) -> Result<(), Error> {
        validate_socket(&socket)?;
        if AgentSocket::is_builtin(&socket.path) {
            return Err(Error::BuiltinLocation(socket.path));
        }
        if self.socket(&socket.path).is_some() {
            return Err(Error::SocketExists(socket.path));
        }
        self.sockets.push(socket);
        Ok(())
    }

    /// Configured keys are kept; they show as offline unless seen elsewhere.
    pub fn remove_socket(&mut self, path: &Path) -> Result<(), Error> {
        let index = self
            .sockets
            .iter()
            .position(|s| s.path == path)
            .ok_or_else(|| Error::SocketNotFound(path.to_path_buf()))?;
        self.sockets.remove(index);
        Ok(())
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
    fn removing_a_socket_keeps_its_keys() {
        let mut s = sample();
        s.remove_socket(Path::new("/tmp/custom.sock")).unwrap();
        assert!(s.sockets.is_empty());
        assert_eq!(s.keys.len(), 1, "configured keys survive socket removal");
    }

    #[test]
    fn builtin_paths_cannot_be_added_as_custom() {
        let builtin = AgentSocket::defaults()
            .into_iter()
            .next()
            .expect("home dir");
        let mut s = sample();
        let e = s
            .add_socket(AgentSocket::new("Mine", &builtin.path))
            .unwrap_err();
        assert!(matches!(e, Error::BuiltinLocation(_)), "{e:?}");
    }
}
