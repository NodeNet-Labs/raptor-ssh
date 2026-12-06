//! The settings file: the only state the app saves and reads back.

use std::collections::BTreeMap;
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub version: u32,
    /// Where the generated config and keys go, written with `~` as is.
    pub output_dir: String,
    pub extra_socket_paths: Vec<String>,
    pub keys: Vec<Key>,
    pub hosts: Vec<Host>,
}

/// A key the user picked from an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// `SHA256:…`, the key's identity.
    pub fingerprint: String,
    pub name: String,
    /// The line for its `.pub` file: `<type> <base64> [comment]`.
    pub public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub alias: String,
    pub host_name: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub key_fingerprint: String,
    pub socket_path: Option<String>,
    /// Any other ssh_config options, as option name → value.
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Read(#[from] io::Error),
    #[error(transparent)]
    Parse(#[from] serde_json::Error),
    #[error("it is settings version {0}, and this app only reads version {VERSION}")]
    UnsupportedVersion(u32),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            output_dir: "~/.ssh/raptor-ssh".to_string(),
            extra_socket_paths: Vec::new(),
            keys: Vec::new(),
            hosts: Vec::new(),
        }
    }
}

/// A missing file gives the defaults. Any other problem is an error, and the
/// file is left as it is for the user to fix.
pub fn load(path: &Path) -> Result<Settings, LoadError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(e.into()),
    };
    let settings: Settings = serde_json::from_slice(&bytes)?;
    if settings.version != VERSION {
        return Err(LoadError::UnsupportedVersion(settings.version));
    }
    Ok(settings)
}

/// Writes a temp file and renames it over `path`, so a failed save leaves
/// the old file intact. The file is private (0600).
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(settings).expect("settings serialize to JSON");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut temp_path = path.as_os_str().to_owned();
    temp_path.push(".tmp");
    let mut file = File::create(&temp_path)?;
    // File::create keeps the mode of a temp file left by a crash.
    file.set_permissions(Permissions::from_mode(0o600))?;
    file.write_all(&json)?;
    file.sync_all()?;
    fs::rename(&temp_path, path)
}
