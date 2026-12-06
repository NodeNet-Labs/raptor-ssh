use std::io;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::SshKey;
use super::protocol;
use crate::settings::AgentSocket;

/// How long to wait on a socket before treating the agent as hung.
const IO_TIMEOUT: Duration = Duration::from_secs(2);

impl AgentSocket {
    /// The subset of `sockets` that currently accept connections.
    pub fn discover(sockets: &[Self]) -> Vec<Self> {
        sockets.iter().filter(|s| s.is_online()).cloned().collect()
    }

    /// Whether an agent is listening. A leftover socket file from a closed
    /// password manager exists on disk but refuses connections, so this
    /// connects rather than checking the path.
    pub fn is_online(&self) -> bool {
        self.connect().is_ok()
    }

    /// Ask the agent for its public keys. Always goes to the socket; never cached.
    pub fn fetch_keys(&self) -> io::Result<Vec<SshKey>> {
        let mut stream = self.connect()?;
        protocol::request_identities(&mut stream)?
            .into_iter()
            .map(|(blob, comment)| SshKey::from_blob(&blob, &comment))
            .collect()
    }

    fn connect(&self) -> io::Result<UnixStream> {
        let stream = UnixStream::connect(&self.path)?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::protocol::testutil::{frame, identities_answer, put_string};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;

    /// Socket path in the temp dir, unique per test. Kept short: macOS caps
    /// Unix socket paths at 104 bytes.
    fn temp_socket_path(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("rs-{}-{tag}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    /// Spawn a fake agent that answers every identities request with `reply`.
    /// Connections that close without sending anything (like `is_online`) are ignored.
    fn spawn_fake_agent(path: &Path, reply: Vec<u8>) {
        let listener = UnixListener::bind(path).unwrap();
        thread::spawn(move || {
            for mut conn in listener.incoming().flatten() {
                let mut header = [0u8; 4];
                if conn.read_exact(&mut header).is_err() {
                    continue;
                }
                let mut body = vec![0u8; u32::from_be_bytes(header) as usize];
                if conn.read_exact(&mut body).is_ok() {
                    let _ = conn.write_all(&frame(&reply));
                }
            }
        });
    }

    fn ed25519_blob() -> Vec<u8> {
        let mut blob = Vec::new();
        put_string(&mut blob, b"ssh-ed25519");
        put_string(&mut blob, &[7u8; 32]);
        blob
    }

    #[test]
    fn fetches_keys_from_fake_agent() {
        let path = temp_socket_path("fetch");
        let blob = ed25519_blob();
        spawn_fake_agent(&path, identities_answer(&[(&blob, "work"), (&blob, "")]));

        let socket = AgentSocket::new("Fake", &path);
        assert!(socket.is_online());

        let keys = socket.fetch_keys().unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].algorithm, "ssh-ed25519");
        assert_eq!(keys[0].comment.as_deref(), Some("work"));
        assert_eq!(keys[1].comment, None);
        assert_eq!(keys[0].fingerprint, keys[1].fingerprint);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_and_stale_sockets_are_offline() {
        let missing = AgentSocket::new("Missing", temp_socket_path("missing"));
        assert!(!missing.is_online());
        assert!(missing.fetch_keys().is_err());

        // Bind then drop: the file stays on disk but nothing is listening.
        let stale_path = temp_socket_path("stale");
        drop(UnixListener::bind(&stale_path).unwrap());
        assert!(stale_path.exists());
        assert!(!AgentSocket::new("Stale", &stale_path).is_online());

        let _ = std::fs::remove_file(&stale_path);
    }

    #[test]
    fn discover_keeps_only_online_sockets() {
        let online_path = temp_socket_path("online");
        spawn_fake_agent(&online_path, identities_answer(&[]));

        let online = AgentSocket::new("Online", &online_path);
        let offline = AgentSocket::new("Offline", temp_socket_path("offline"));

        assert_eq!(
            AgentSocket::discover(&[offline, online.clone()]),
            vec![online]
        );

        let _ = std::fs::remove_file(&online_path);
    }
}
