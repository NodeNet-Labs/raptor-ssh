use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use raptor::agent;

/// A real `ssh-agent` in the foreground, stopped when dropped.
struct SshAgent(Child);

impl Drop for SshAgent {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn start_ssh_agent(socket_path: &Path) -> SshAgent {
    let child = Command::new("ssh-agent")
        .arg("-D")
        .arg("-a")
        .arg(socket_path)
        .spawn()
        .unwrap();
    let agent = SshAgent(child);
    let deadline = Instant::now() + Duration::from_secs(5);
    // The socket file appears at bind, a moment before the agent listens.
    while UnixStream::connect(socket_path).is_err() {
        assert!(Instant::now() < deadline, "ssh-agent didn't start");
        thread::sleep(Duration::from_millis(20));
    }
    agent
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?} failed: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn lists_the_keys_of_a_real_ssh_agent() {
    let dir = tempfile::tempdir().unwrap();
    let socket_path = dir.path().join("agent.sock");
    let key_path = dir.path().join("id_test");
    let _agent = start_ssh_agent(&socket_path);
    run(Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test key", "-f"])
        .arg(&key_path));
    run(Command::new("ssh-add")
        .arg(&key_path)
        .env("SSH_AUTH_SOCK", &socket_path));
    let ssh_keygen_fingerprint = run(Command::new("ssh-keygen")
        .args(["-l", "-E", "sha256", "-f"])
        .arg(key_path.with_extension("pub")));
    let public_key_line = std::fs::read_to_string(key_path.with_extension("pub")).unwrap();

    let keys = agent::list_keys(&socket_path, Duration::from_secs(2)).unwrap();

    assert_eq!(keys.len(), 1);
    let key = &keys[0];
    assert!(ssh_keygen_fingerprint.contains(&key.fingerprint));
    assert_eq!(
        format!("{} {} {}\n", key.key_type, key.base64, key.comment),
        public_key_line
    );
}

#[test]
fn an_agent_that_never_answers_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let socket_path = dir.path().join("silent.sock");
    // Bound but never accepting: connecting works, the answer never comes.
    let _listener = UnixListener::bind(&socket_path).unwrap();
    let started = Instant::now();

    let result = agent::list_keys(&socket_path, Duration::from_millis(200));

    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
}
