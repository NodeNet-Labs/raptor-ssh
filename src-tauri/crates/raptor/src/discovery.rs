//! Where agent sockets may be. Adding an agent is one row in a table.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Sockets at a fixed place under the home directory. Paths for another OS
/// simply don't exist, so one table serves macOS and Linux.
const HOME_SOCKETS: &[(&str, &str)] = &[
    (
        "1Password",
        "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock",
    ),
    ("1Password", ".1password/agent.sock"),
    ("Bitwarden", ".bitwarden-ssh-agent.sock"),
    (
        "Bitwarden (App Store)",
        "Library/Containers/com.bitwarden.desktop/Data/.bitwarden-ssh-agent.sock",
    ),
    (
        "Bitwarden (Snap)",
        "snap/bitwarden/current/.bitwarden-ssh-agent.sock",
    ),
    (
        "Bitwarden (Flatpak)",
        ".var/app/com.bitwarden.desktop/data/.bitwarden-ssh-agent.sock",
    ),
    ("Proton Pass", ".ssh/proton-pass-agent.sock"),
    ("Proton Pass", ".ssh/proton-pass-ssh-agent.sock"),
    (
        "Secretive",
        "Library/Containers/com.maxgoedjen.Secretive.SecretAgent/Data/socket.ssh",
    ),
    ("GnuPG", ".gnupg/S.gpg-agent.ssh"),
];

/// Sockets under `$XDG_RUNTIME_DIR` (Linux).
const RUNTIME_DIR_SOCKETS: &[(&str, &str)] = &[
    ("GnuPG", "gnupg/S.gpg-agent.ssh"),
    ("GNOME Keyring", "keyring/ssh"),
    ("GNOME Keyring", "gcr/ssh"),
    ("GNOME Keyring", "gcr4/ssh"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A known agent location, or one of ssh-agent's own folders.
    BuiltIn,
    /// `$SSH_AUTH_SOCK`, whose path can change every login.
    Shell,
    /// One of the settings' extra socket paths.
    UserAdded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub label: String,
    pub source: Source,
}

/// The candidates that exist and are sockets, each real socket once. When
/// two paths lead to one socket (`$SSH_AUTH_SOCK` is often a symlink to an
/// agent's own socket), the first row in the order below names it.
pub fn discover(
    env: &HashMap<String, String>,
    home: &Path,
    extra_paths: &[PathBuf],
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut add = |source: Source, label: &str, path: PathBuf| {
        candidates.push(Candidate {
            path,
            label: label.to_string(),
            source,
        })
    };
    for (label, relative_path) in HOME_SOCKETS {
        add(Source::BuiltIn, label, home.join(relative_path));
    }
    if let Some(runtime_dir) = env.get("XDG_RUNTIME_DIR") {
        for (label, relative_path) in RUNTIME_DIR_SOCKETS {
            let path = Path::new(runtime_dir).join(relative_path);
            add(Source::BuiltIn, label, path);
        }
    }
    // OpenSSH 10.1 moved ssh-agent's sockets from $TMPDIR/ssh-*/agent.* to
    // ~/.ssh/agent/.
    for path in entries_starting_with(&home.join(".ssh/agent"), "") {
        add(Source::BuiltIn, "ssh-agent", path);
    }
    let temp_dir = env.get("TMPDIR").map_or("/tmp", String::as_str);
    for dir in entries_starting_with(Path::new(temp_dir), "ssh-") {
        for path in entries_starting_with(&dir, "agent.") {
            add(Source::BuiltIn, "ssh-agent", path);
        }
    }
    if let Some(path) = env.get("SSH_AUTH_SOCK") {
        add(Source::Shell, "Current shell", PathBuf::from(path));
    }
    for path in extra_paths {
        add(Source::UserAdded, "Added by you", path.clone());
    }

    let mut real_paths = HashSet::new();
    let mut sockets = Vec::new();
    for candidate in candidates {
        let Ok(real_path) = fs::canonicalize(&candidate.path) else {
            continue;
        };
        if is_socket(&real_path) && real_paths.insert(real_path) {
            sockets.push(candidate);
        }
    }
    sockets
}

/// A folder that can't be read has no entries.
fn entries_starting_with(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
        .map(|entry| entry.path())
        .collect()
}

fn is_socket(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
}
