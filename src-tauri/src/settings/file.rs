//! Reading and writing `settings.json`.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{CURRENT_VERSION, Settings};
use crate::fsutil::{unix_now, with_suffix, write_atomic};

/// How [`Settings::load`] found the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LoadStatus {
    Loaded,
    /// No file yet; defaults were returned and nothing was written.
    Missing,
    /// Some hand-edited entries broke the rules and were left out; the UI
    /// should show `dropped`. The file as it was is copied to `backup`, since
    /// the next save drops them from it too.
    Repaired {
        dropped: Vec<String>,
        backup: PathBuf,
    },
    /// The file could not be parsed. It was moved to `backup` and defaults
    /// were returned; the UI should show `reason`.
    Recovered {
        backup: PathBuf,
        reason: String,
    },
}

impl Settings {
    /// `<config dir>/raptor-ssh/settings.json`.
    pub fn default_path() -> io::Result<PathBuf> {
        dirs::config_dir()
            .map(|dir| dir.join("raptor-ssh").join("settings.json"))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "could not determine the config directory",
                )
            })
    }

    pub(super) fn load(path: &Path) -> io::Result<(Self, LoadStatus)> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), LoadStatus::Missing));
            }
            Err(e) => return Err(e),
        };

        let recover = |reason: String| -> io::Result<(Self, LoadStatus)> {
            let backup = with_suffix(path, &format!(".bak-{}", unix_now()));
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
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "settings file is version {version}, but this build only supports up to \
                     {CURRENT_VERSION}; update Raptor SSH"
                ),
            ));
        }

        match Self::deserialize(value) {
            Ok(mut settings) => {
                // Before the key replay, which would let a duplicate overwrite
                // the first entry instead of being dropped.
                settings.dedupe();
                let mut dropped = settings.drop_invalid_sockets();
                dropped.extend(settings.drop_invalid_keys());
                if dropped.is_empty() {
                    return Ok((settings, LoadStatus::Loaded));
                }
                let backup = with_suffix(path, &format!(".bak-{}", unix_now()));
                fs::copy(path, &backup)?;
                Ok((settings, LoadStatus::Repaired { dropped, backup }))
            }
            Err(e) => recover(e.to_string()),
        }
    }

    /// Write atomically: a temp file in the same directory, then rename.
    pub(super) fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        json.push(b'\n');
        write_atomic(path, &json, None)
    }

    /// Drop duplicate socket paths and key fingerprints (first one wins), in
    /// case the file was edited by hand. Silent: no warning and no backup.
    fn dedupe(&mut self) {
        let mut paths = HashSet::new();
        self.sockets.retain(|s| paths.insert(s.socket.path.clone()));
        let mut fingerprints = HashSet::new();
        self.keys
            .retain(|k| fingerprints.insert(k.key.fingerprint.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::{self, config, sample};

    #[test]
    fn missing_file_gives_defaults_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (settings, status) = Settings::load(&path).unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(status, LoadStatus::Missing);
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");
        let settings = sample();
        settings.save(&path).unwrap();

        assert!(!with_suffix(&path, ".tmp").exists());
        let (loaded, status) = Settings::load(&path).unwrap();
        assert_eq!(status, LoadStatus::Loaded);
        assert_eq!(loaded, settings);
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
        bare.configure_key(testutil::key("b", Some("c")), None, config("Bare", "bare"))
            .unwrap();
        let key = &serde_json::to_value(bare).unwrap()["keys"][0];
        for absent in ["hostname", "port", "user", "options", "last_socket"] {
            assert!(key.get(absent).is_none(), "{absent} should be skipped");
        }
    }

    #[test]
    fn missing_fields_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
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
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        // Invalid JSON, and valid JSON with the wrong types.
        for contents in ["{ not json", r#"{ "sockets": "nope" }"#] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            fs::write(&path, contents).unwrap();

            let (settings, status) = Settings::load(&path).unwrap();
            assert_eq!(settings, Settings::default());
            let LoadStatus::Recovered { backup, .. } = status else {
                panic!("expected Recovered for {contents:?}, got {status:?}");
            };
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(&backup).unwrap(), contents);
        }
    }

    #[test]
    fn newer_version_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let contents = r#"{ "version": 99, "sockets": "future format" }"#;
        fs::write(&path, contents).unwrap();

        let e = Settings::load(&path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }

    #[test]
    fn hand_edited_duplicates_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = sample();
        settings.sockets.push(settings.sockets[0].clone());
        settings.keys.push(settings.keys[0].clone());
        settings.save(&path).unwrap();

        let (loaded, _) = Settings::load(&path).unwrap();
        assert_eq!(loaded.sockets.len(), 1);
        assert_eq!(loaded.keys.len(), 1);
    }

    #[test]
    fn invalid_hand_edited_entries_are_dropped_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let key = |fp: &str, name: &str, host: &str, options: serde_json::Value| {
            serde_json::json!({
                "key": { "algorithm": "ssh-ed25519", "public_key": "AAAA",
                         "fingerprint": format!("SHA256:{fp}"), "comment": null },
                "name": name, "host": host, "options": options,
            })
        };
        let no_options = serde_json::json!({});
        let contents = serde_json::json!({
            "sockets": [
                { "name": "Good", "path": "/tmp/good.sock" },
                { "name": "Relative", "path": "relative.sock" },
                { "name": "Bell\u{7}", "path": "/tmp/bell.sock" },
                { "name": "Quote", "path": "/tmp/a\"b.sock" },
            ],
            "keys": [
                key("a", "Work", "work", no_options.clone()),
                key("b", "work", "other", no_options.clone()),
                key("c", "Injected", "x\nHost *", no_options),
                key("d", "Reserved", "reserved", serde_json::json!({ "IdentitiesOnly": "no" })),
                key("e", "Newline", "newline", serde_json::json!({ "ProxyCommand": "a\nHost *" })),
                key("f\nHost *", "Fingerprint", "fingerprint", serde_json::json!({})),
            ],
        })
        .to_string();
        fs::write(&path, &contents).unwrap();

        let (settings, status) = Settings::load(&path).unwrap();
        let LoadStatus::Repaired { dropped, backup } = status else {
            panic!("expected Repaired, got {status:?}");
        };
        assert!(!dropped.is_empty());
        assert_eq!(fs::read_to_string(backup).unwrap(), contents);
        let sockets: Vec<_> = settings
            .sockets
            .iter()
            .map(|s| s.socket.name.as_str())
            .collect();
        assert_eq!(sockets, ["Good"]);
        let keys: Vec<_> = settings
            .keys
            .iter()
            .map(|k| k.config.name.as_str())
            .collect();
        assert_eq!(keys, ["Work"]);
    }
}
