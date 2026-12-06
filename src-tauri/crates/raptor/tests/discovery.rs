use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::Path;

use raptor::discovery::{self, Candidate, Source};

fn listen(path: &Path) -> UnixListener {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    UnixListener::bind(path).unwrap()
}

fn candidate(source: Source, label: &str, path: &Path) -> Candidate {
    Candidate {
        label: label.to_string(),
        path: path.to_path_buf(),
        source,
    }
}

#[test]
fn finds_each_socket_once_and_nothing_else() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let runtime_dir = root.path().join("runtime");
    let temp_dir = root.path().join("temp");
    let one_password = home.join(".1password/agent.sock");
    let gcr = runtime_dir.join("gcr/ssh");
    let new_ssh_agent = home.join(".ssh/agent/s.1");
    let old_ssh_agent = temp_dir.join("ssh-x/agent.1");
    let custom = home.join("c.sock");
    let sockets = [&one_password, &gcr, &new_ssh_agent, &old_ssh_agent, &custom];
    let _listeners = sockets.map(|path| listen(path));
    // Not sockets: a regular file where Bitwarden's socket would be, and a
    // symlink to the 1Password socket as $SSH_AUTH_SOCK (a duplicate).
    fs::write(home.join(".bitwarden-ssh-agent.sock"), "").unwrap();
    let auth_sock = root.path().join("auth.sock");
    symlink(&one_password, &auth_sock).unwrap();
    let env = HashMap::from([
        (
            "XDG_RUNTIME_DIR".to_string(),
            runtime_dir.display().to_string(),
        ),
        ("TMPDIR".to_string(), temp_dir.display().to_string()),
        ("SSH_AUTH_SOCK".to_string(), auth_sock.display().to_string()),
    ]);
    let extra_paths = [custom.clone(), "/no/such.sock".into()];

    let candidates = discovery::discover(&env, &home, &extra_paths);

    assert_eq!(
        candidates,
        [
            candidate(Source::BuiltIn, "1Password", &one_password),
            candidate(Source::BuiltIn, "GNOME Keyring", &gcr),
            candidate(Source::BuiltIn, "ssh-agent", &new_ssh_agent),
            candidate(Source::BuiltIn, "ssh-agent", &old_ssh_agent),
            candidate(Source::UserAdded, "Added by you", &custom),
        ]
    );
}
