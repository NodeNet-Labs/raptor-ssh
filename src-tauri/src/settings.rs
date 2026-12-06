//! Persistent app settings: the agent sockets to check and the configured keys.
//!
//! Stored as JSON at `<config dir>/raptor-ssh/settings.json`. Keys that have
//! not been configured are never stored here; they only exist while an online
//! agent reports them.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::agent::{AgentSocket, SshKey};
use crate::fsutil::{with_suffix, write_atomic};

pub const CURRENT_VERSION: u32 = 1;

/// ssh_config keywords (lowercase) that have a dedicated field or are always
/// written by the app, so they may not be set through [`KeyConfig::options`].
pub const RESERVED_OPTIONS: &[&str] = &[
    "host",
    "match",
    "hostname",
    "port",
    "user",
    "identityfile",
    "identitiesonly",
    "identityagent",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// Also check `$SSH_AUTH_SOCK` (never persisted as a socket entry).
    pub include_env_socket: bool,
    /// Don't offer to add the `Include` line after saving a key.
    pub hide_include_prompt: bool,
    /// Check the agents when the app starts. When off, the app opens with
    /// the saved keys and no agent is contacted until the user refreshes.
    pub refresh_on_launch: bool,
    /// Check the agents whenever the window gains focus. Off by default:
    /// a locked password manager asks to be unlocked on every check.
    pub refresh_on_focus: bool,
    pub sockets: Vec<SocketEntry>,
    pub keys: Vec<ConfiguredKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketEntry {
    #[serde(flatten)]
    pub socket: AgentSocket,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguredKey {
    /// Copy of the key as last seen, so offline keys can still be shown and
    /// their `.pub` files written.
    pub key: SshKey,
    /// Path of the socket the key was last seen on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_socket: Option<PathBuf>,
    #[serde(flatten)]
    pub config: KeyConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyConfig {
    /// Display name; its kebab-case form names the `.pub` file.
    pub name: String,
    /// The `Host` alias in the generated ssh config.
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Any other ssh_config options, written one per line in key order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
}

/// How [`Settings::load`] found the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStatus {
    Loaded,
    /// No file yet; defaults were returned and nothing was written.
    Missing,
    /// The file could not be parsed. It was moved to `backup` and defaults
    /// were returned; the UI should show `reason`.
    Recovered {
        backup: PathBuf,
        reason: String,
    },
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            include_env_socket: true,
            hide_include_prompt: false,
            refresh_on_launch: true,
            refresh_on_focus: false,
            sockets: Vec::new(),
            keys: Vec::new(),
        }
    }
}

impl Settings {
    /// `<config dir>/raptor-ssh/settings.json`.
    pub fn default_path() -> io::Result<PathBuf> {
        dirs::config_dir()
            .map(|dir| dir.join("raptor-ssh").join("settings.json"))
            .ok_or_else(|| {
                err(
                    io::ErrorKind::NotFound,
                    "could not determine the config directory",
                )
            })
    }

    pub fn load(path: &Path) -> io::Result<(Self, LoadStatus)> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), LoadStatus::Missing));
            }
            Err(e) => return Err(e),
        };

        let recover = |reason: String| -> io::Result<(Self, LoadStatus)> {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let backup = with_suffix(path, &format!(".bak-{secs}"));
            fs::rename(path, &backup)?;
            Ok((Self::default(), LoadStatus::Recovered { backup, reason }))
        };

        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(e) => return recover(e.to_string()),
        };

        // Check the version before the full parse, so a file from a newer
        // release is left untouched rather than treated as corrupt.
        if let Some(version) = value.get("version").and_then(|v| v.as_u64())
            && version > u64::from(CURRENT_VERSION)
        {
            return Err(err(
                io::ErrorKind::InvalidData,
                format!(
                    "settings file is version {version}, but this build only supports up to \
                     {CURRENT_VERSION}; update Raptor SSH"
                ),
            ));
        }

        match Self::deserialize(value) {
            Ok(mut settings) => {
                settings.dedupe();
                Ok((settings, LoadStatus::Loaded))
            }
            Err(e) => recover(e.to_string()),
        }
    }

    /// Write atomically: a temp file in the same directory, then rename.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        json.push(b'\n');
        write_atomic(path, &json, None)
    }

    // ---- sockets ----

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

    // ---- keys ----

    pub fn key(&self, fingerprint: &str) -> Option<&ConfiguredKey> {
        self.keys.iter().find(|k| k.key.fingerprint == fingerprint)
    }

    pub fn key_mut(&mut self, fingerprint: &str) -> Option<&mut ConfiguredKey> {
        self.keys
            .iter_mut()
            .find(|k| k.key.fingerprint == fingerprint)
    }

    /// Insert or update the configuration for `key`. `last_socket` only
    /// overwrites the stored value when `Some`.
    pub fn configure_key(
        &mut self,
        key: SshKey,
        last_socket: Option<PathBuf>,
        mut config: KeyConfig,
    ) -> io::Result<()> {
        config.normalize();
        config.validate()?;

        let stem = config.file_stem();
        for other in self
            .keys
            .iter()
            .filter(|k| k.key.fingerprint != key.fingerprint)
        {
            if other.config.file_stem() == stem {
                return Err(err(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "the name \"{}\" is already used by \"{}\"",
                        config.name, other.config.name
                    ),
                ));
            }
            if other.config.host.eq_ignore_ascii_case(&config.host) {
                return Err(err(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "the host \"{}\" is already used by \"{}\"",
                        config.host, other.config.name
                    ),
                ));
            }
        }

        match self.key_mut(&key.fingerprint) {
            Some(existing) => {
                existing.key = key;
                existing.config = config;
                if last_socket.is_some() {
                    existing.last_socket = last_socket;
                }
            }
            None => self.keys.push(ConfiguredKey {
                key,
                last_socket,
                config,
            }),
        }
        Ok(())
    }

    pub fn unconfigure_key(&mut self, fingerprint: &str) -> io::Result<ConfiguredKey> {
        let index = self
            .keys
            .iter()
            .position(|k| k.key.fingerprint == fingerprint)
            .ok_or_else(|| {
                err(
                    io::ErrorKind::NotFound,
                    format!("no configured key {fingerprint}"),
                )
            })?;
        Ok(self.keys.remove(index))
    }

    /// Drop duplicate socket paths and key fingerprints (first one wins), in
    /// case the file was edited by hand.
    fn dedupe(&mut self) {
        let mut paths = HashSet::new();
        self.sockets.retain(|s| paths.insert(s.socket.path.clone()));
        let mut fingerprints = HashSet::new();
        self.keys
            .retain(|k| fingerprints.insert(k.key.fingerprint.clone()));
    }
}

impl KeyConfig {
    /// Kebab-case form of `name`, used for the `.pub` file name.
    /// `"Work GitHub (old)"` → `"work-github-old"`.
    pub fn file_stem(&self) -> String {
        let mut stem = String::new();
        for c in self.name.chars().flat_map(char::to_lowercase) {
            if c.is_alphanumeric() {
                stem.push(c);
            } else if !stem.is_empty() && !stem.ends_with('-') {
                stem.push('-');
            }
        }
        stem.truncate(stem.trim_end_matches('-').len());
        stem
    }

    /// Trim whitespace and turn empty optional fields into `None`, since the
    /// frontend will send `""` for blank inputs.
    fn normalize(&mut self) {
        fn opt(s: &mut Option<String>) {
            *s = s
                .take()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty());
        }
        self.name = self.name.trim().to_owned();
        self.host = self.host.trim().to_owned();
        opt(&mut self.hostname);
        opt(&mut self.user);
        self.options = std::mem::take(&mut self.options)
            .into_iter()
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect();
    }

    fn validate(&self) -> io::Result<()> {
        let invalid = |msg: String| Err(err(io::ErrorKind::InvalidInput, msg));

        if self.file_stem().is_empty() {
            return invalid("name must contain at least one letter or digit".into());
        }
        if self.name.chars().any(char::is_control) {
            return invalid("name must be a single line".into());
        }
        if !is_token(&self.host) {
            return invalid("host must be non-empty with no spaces".into());
        }
        if let Some(hostname) = &self.hostname
            && !is_token(hostname)
        {
            return invalid("hostname must not contain spaces".into());
        }
        if let Some(user) = &self.user
            && !is_token(user)
        {
            return invalid("user must not contain spaces".into());
        }
        if self.port == Some(0) {
            return invalid("port must be between 1 and 65535".into());
        }
        for (key, value) in &self.options {
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
                return invalid(format!("\"{key}\" is not a valid ssh option name"));
            }
            if RESERVED_OPTIONS.contains(&key.to_ascii_lowercase().as_str()) {
                return invalid(format!(
                    "\"{key}\" has its own field and can't be set as an option"
                ));
            }
            if value.is_empty() || value.chars().any(char::is_control) {
                return invalid(format!("option \"{key}\" needs a single-line value"));
            }
        }
        Ok(())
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

/// Non-empty, no whitespace or control characters.
fn is_token(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn socket_not_found(path: &Path) -> io::Error {
    err(
        io::ErrorKind::NotFound,
        format!("no socket at {}", path.display()),
    )
}

fn err(kind: io::ErrorKind, msg: impl Into<String>) -> io::Error {
    io::Error::new(kind, msg.into())
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("raptor-settings-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn key(fp: &str) -> SshKey {
        SshKey {
            algorithm: "ssh-ed25519".into(),
            public_key: "AAAA".into(),
            fingerprint: format!("SHA256:{fp}"),
            comment: None,
        }
    }

    fn config(name: &str, host: &str) -> KeyConfig {
        KeyConfig {
            name: name.into(),
            host: host.into(),
            ..Default::default()
        }
    }

    fn sample() -> Settings {
        let mut s = Settings::default();
        s.add_socket(AgentSocket::new("Custom", "/tmp/custom.sock"))
            .unwrap();
        let mut cfg = config("Work GitHub", "github-work");
        cfg.hostname = Some("github.com".into());
        cfg.port = Some(22);
        cfg.user = Some("git".into());
        cfg.options.insert("ForwardAgent".into(), "yes".into());
        s.configure_key(key("a"), Some("/tmp/custom.sock".into()), cfg)
            .unwrap();
        s
    }

    // ---- load / save ----

    #[test]
    fn missing_file_gives_defaults_without_writing() {
        let path = temp_dir().join("settings.json");
        let (settings, status) = Settings::load(&path).unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(status, LoadStatus::Missing);
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir();
        let path = dir.join("nested").join("settings.json");
        let settings = sample();
        settings.save(&path).unwrap();

        assert!(!with_suffix(&path, ".tmp").exists());
        let (loaded, status) = Settings::load(&path).unwrap();
        assert_eq!(status, LoadStatus::Loaded);
        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn json_shape_is_flat_and_skips_empty_fields() {
        let json = serde_json::to_value(sample()).unwrap();
        let socket = &json["sockets"][0];
        assert_eq!(socket["name"], "Custom");
        assert_eq!(socket["enabled"], true);

        let key = &json["keys"][0];
        assert_eq!(key["name"], "Work GitHub");
        assert_eq!(key["port"], 22);
        assert_eq!(key["options"]["ForwardAgent"], "yes");
        assert_eq!(key["key"]["fingerprint"], "SHA256:a");

        let mut bare = Settings::default();
        bare.configure_key(key_with_comment(), None, config("Bare", "bare"))
            .unwrap();
        let key = &serde_json::to_value(bare).unwrap()["keys"][0];
        for absent in ["hostname", "port", "user", "options", "last_socket"] {
            assert!(key.get(absent).is_none(), "{absent} should be skipped");
        }
    }

    fn key_with_comment() -> SshKey {
        SshKey {
            comment: Some("c".into()),
            ..key("b")
        }
    }

    #[test]
    fn missing_fields_use_defaults() {
        let path = temp_dir().join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{ "sockets": [ { "name": "X", "path": "/tmp/x.sock" } ] }"#,
        )
        .unwrap();

        let (settings, status) = Settings::load(&path).unwrap();
        assert_eq!(status, LoadStatus::Loaded);
        assert_eq!(settings.version, CURRENT_VERSION);
        assert!(settings.include_env_socket);
        assert!(settings.refresh_on_launch);
        assert!(!settings.refresh_on_focus);
        assert!(settings.sockets[0].enabled);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        // Invalid JSON, and valid JSON with the wrong types.
        for contents in ["{ not json", r#"{ "sockets": "nope" }"#] {
            let path = temp_dir().join("settings.json");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();

            let (settings, status) = Settings::load(&path).unwrap();
            assert_eq!(settings, Settings::default());
            let LoadStatus::Recovered { backup, .. } = status else {
                panic!("expected Recovered for {contents:?}, got {status:?}");
            };
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(&backup).unwrap(), contents);
            let _ = fs::remove_dir_all(path.parent().unwrap());
        }
    }

    #[test]
    fn newer_version_is_left_untouched() {
        let path = temp_dir().join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let contents = r#"{ "version": 99, "sockets": "future format" }"#;
        fs::write(&path, contents).unwrap();

        let e = Settings::load(&path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn hand_edited_duplicates_are_dropped() {
        let path = temp_dir().join("settings.json");
        let mut settings = sample();
        settings.sockets.push(settings.sockets[0].clone());
        settings.keys.push(settings.keys[0].clone());
        settings.save(&path).unwrap();

        let (loaded, _) = Settings::load(&path).unwrap();
        assert_eq!(loaded.sockets.len(), 1);
        assert_eq!(loaded.keys.len(), 1);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    // ---- sockets ----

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

    // ---- keys ----

    #[test]
    fn file_stem_is_kebab_case() {
        for (name, stem) in [
            ("Work GitHub", "work-github"),
            ("  My_Key  2 ", "my-key-2"),
            ("Work GitHub (old)", "work-github-old"),
            ("ÄBC", "äbc"),
            ("!!!", ""),
        ] {
            assert_eq!(config(name, "h").file_stem(), stem, "{name:?}");
        }
    }

    #[test]
    fn configure_normalizes_blank_fields() {
        let mut s = Settings::default();
        let mut cfg = config("  Name ", " host ");
        cfg.hostname = Some("  ".into());
        cfg.user = Some(" git ".into());
        s.configure_key(key("a"), None, cfg).unwrap();

        let stored = &s.key("SHA256:a").unwrap().config;
        assert_eq!(stored.name, "Name");
        assert_eq!(stored.host, "host");
        assert_eq!(stored.hostname, None);
        assert_eq!(stored.user.as_deref(), Some("git"));
    }

    #[test]
    fn configure_rejects_invalid_input() {
        let mut s = Settings::default();
        let cases = [
            config("!!!", "h"),
            config("Name", ""),
            config("Name", "has space"),
            KeyConfig {
                port: Some(0),
                ..config("Name", "h")
            },
            KeyConfig {
                hostname: Some("a b".into()),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("HostName".into(), "x".into())].into(),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("identityfile".into(), "x".into())].into(),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("IdentitiesOnly".into(), "no".into())].into(),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("IdentityAgent".into(), "x".into())].into(),
                ..config("Name", "h")
            },
            config("Two\nlines", "h"),
            KeyConfig {
                options: [("Bad Key".into(), "x".into())].into(),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("ForwardAgent".into(), "".into())].into(),
                ..config("Name", "h")
            },
            KeyConfig {
                options: [("ForwardAgent".into(), "a\nb".into())].into(),
                ..config("Name", "h")
            },
        ];
        for cfg in cases {
            let e = s.configure_key(key("a"), None, cfg.clone()).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{cfg:?}");
        }
        assert!(s.keys.is_empty());
    }

    #[test]
    fn configure_rejects_clashing_names_and_hosts() {
        let mut s = sample(); // "Work GitHub" / "github-work"
        let e = s
            .configure_key(key("b"), None, config("work-github", "other"))
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        let e = s
            .configure_key(key("b"), None, config("Other", "GitHub-Work"))
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);

        // Re-saving the same key with its own name and host is fine.
        s.configure_key(key("a"), None, config("Work GitHub", "github-work"))
            .unwrap();
    }

    #[test]
    fn reconfigure_updates_in_place_and_keeps_last_socket() {
        let mut s = sample();
        let updated = SshKey {
            comment: Some("new comment".into()),
            ..key("a")
        };
        s.configure_key(updated, None, config("Renamed", "renamed"))
            .unwrap();

        assert_eq!(s.keys.len(), 1);
        let k = &s.keys[0];
        assert_eq!(k.config.name, "Renamed");
        assert_eq!(k.key.comment.as_deref(), Some("new comment"));
        assert_eq!(
            k.last_socket.as_deref(),
            Some(Path::new("/tmp/custom.sock"))
        );
    }
}
