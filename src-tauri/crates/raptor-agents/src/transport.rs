//! Reaching an agent: a Unix socket on macOS and Linux, a named pipe on
//! Windows.

use std::io;
use std::path::Path;
use std::time::Duration;

use crate::SshKey;
use crate::protocol;

/// How long to wait on an agent before treating it as hung.
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// Ask the agent at `path` for its public keys. Always goes to the agent;
/// never cached.
pub fn fetch_keys(path: &Path) -> io::Result<Vec<SshKey>> {
    request_identities(path)?
        .into_iter()
        .map(|(blob, comment)| SshKey::from_blob(&blob, &comment))
        .collect()
}

#[cfg(unix)]
fn request_identities(path: &Path) -> io::Result<Vec<(Vec<u8>, String)>> {
    let mut stream = std::os::unix::net::UnixStream::connect(path)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    protocol::request_identities(&mut stream)
}

/// A pipe opened as a file has no timeouts, so the request runs on its own
/// thread and is abandoned if the agent doesn't answer in time. An agent that
/// never answers keeps that thread blocked for as long as the app runs, one
/// per check; accepted, since agents answer or close the pipe in practice.
#[cfg(windows)]
fn request_identities(path: &Path) -> io::Result<Vec<(Vec<u8>, String)>> {
    let path = path.to_owned();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let answer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .and_then(|mut pipe| protocol::request_identities(&mut pipe));
        let _ = sender.send(answer);
    });
    receiver.recv_timeout(IO_TIMEOUT).unwrap_or_else(|_| {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the agent didn't answer in time",
        ))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::protocol::testutil::{frame, identities_answer, put_string};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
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
    /// Connections that close without sending anything are ignored.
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

        let keys = fetch_keys(&path).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].algorithm, "ssh-ed25519");
        assert_eq!(keys[0].comment.as_deref(), Some("work"));
        assert_eq!(keys[1].comment, None);
        assert_eq!(keys[0].fingerprint, keys[1].fingerprint);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_and_stale_sockets_are_offline() {
        let e = fetch_keys(&temp_socket_path("missing")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);

        // Bind then drop: the file stays on disk but nothing is listening.
        let stale_path = temp_socket_path("stale");
        drop(UnixListener::bind(&stale_path).unwrap());
        assert!(stale_path.exists());
        let e = fetch_keys(&stale_path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::ConnectionRefused);

        let _ = std::fs::remove_file(&stale_path);
    }
}
