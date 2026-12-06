//! Reading and writing `settings.json`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Settings;
use crate::files::{unix_now, with_suffix, write_atomic};
use raptor_agents::AgentSocket;

/// The settings the app starts with.
pub struct Opened {
    pub settings: Settings,
    /// Where to save them. `None` when they can't be saved this session:
    /// there is no config dir, or the file couldn't be read and mustn't be
    /// overwritten.
    pub save_path: Option<PathBuf>,
    /// A problem loading them, to show the user once.
    pub warning: Option<String>,
}

impl Settings {
    /// `<config dir>/raptor-ssh/settings.json`; `None` if there is no config dir.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("raptor-ssh").join("settings.json"))
    }

    /// Load the settings from `path`, usually [`Settings::default_path`].
    /// Never fails: problems become the warning, and turn saving off if the
    /// file mustn't be overwritten.
    pub fn open(path: Option<PathBuf>) -> Opened {
        let Some(path) = path else {
            return Opened {
                settings: Self::default(),
                save_path: None,
                warning: Some(
                    "Couldn't find your config folder, so Raptor SSH can't save its settings \
                     or change your ssh files."
                        .into(),
                ),
            };
        };
        match Self::load(&path) {
            Ok((settings, warning)) => Opened {
                settings,
                save_path: Some(path),
                warning,
            },
            Err(e) => Opened {
                settings: Self::default(),
                warning: Some(format!(
                    "Couldn't load settings from {}: {e}. Raptor SSH won't change it or your \
                     ssh files.",
                    path.display()
                )),
                save_path: None,
            },
        }
    }

    /// Load the settings, with a warning for the user if they had to be
    /// reset. A missing file gives the defaults. A file that won't parse is
    /// renamed to `settings.json.bak-<time>` so the defaults can be saved
    /// in its place without losing it.
    fn load(path: &Path) -> io::Result<(Self, Option<String>)> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Self::default(), None)),
            Err(e) => return Err(e),
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut settings) => {
                // Older versions saved the built-in locations they had found.
                settings
                    .sockets
                    .retain(|s| !AgentSocket::is_builtin(&s.path));
                Ok((settings, None))
            }
            Err(e) => {
                let backup = with_suffix(path, &format!(".bak-{}", unix_now()));
                fs::rename(path, &backup)?;
                let warning = format!(
                    "Your settings file couldn't be read ({e}). It was moved to {} and your \
                     settings were reset.",
                    backup.display()
                );
                Ok((Self::default(), Some(warning)))
            }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testutil::{self, config, sample};

    #[test]
    fn missing_file_gives_defaults_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (settings, warning) = Settings::load(&path).unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(warning, None);
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");
        let settings = sample();
        settings.save(&path).unwrap();

        assert!(!with_suffix(&path, ".tmp").exists());
        let (loaded, warning) = Settings::load(&path).unwrap();
        assert_eq!(warning, None);
        assert_eq!(loaded, settings);
    }

    #[test]
    fn json_shape_is_flat_and_skips_empty_fields() {
        let json = serde_json::to_value(sample()).unwrap();
        assert_eq!(json["refresh_on_launch"], true);
        let socket = &json["sockets"][0];
        assert_eq!(socket["name"], "Custom");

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

        let (settings, warning) = Settings::load(&path).unwrap();
        assert_eq!(warning, None);
        assert!(settings.prefs.include_env_socket);
        assert!(settings.prefs.refresh_on_launch);
        assert_eq!(settings.sockets[0].name, "X");
    }

    #[test]
    fn saved_builtin_locations_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let builtin = AgentSocket::defaults()
            .into_iter()
            .next()
            .expect("home dir");
        let contents = serde_json::json!({ "sockets": [
            { "name": "Renamed built-in", "path": builtin.path, "enabled": false },
            { "name": "Custom", "path": "/tmp/custom.sock", "enabled": true },
        ] });
        fs::write(&path, contents.to_string()).unwrap();

        let (settings, _) = Settings::load(&path).unwrap();
        assert_eq!(
            settings.sockets,
            [AgentSocket::new("Custom", "/tmp/custom.sock")]
        );
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        // Invalid JSON, and valid JSON with the wrong types.
        for contents in ["{ not json", r#"{ "sockets": "nope" }"#] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            fs::write(&path, contents).unwrap();

            let (settings, warning) = Settings::load(&path).unwrap();
            assert_eq!(settings, Settings::default(), "{contents:?}");
            assert!(warning.is_some(), "{contents:?}");
            assert!(!path.exists(), "{contents:?}");
            let backup = fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap();
            assert!(
                backup
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.bak-"),
                "{backup:?}"
            );
            assert_eq!(fs::read_to_string(backup.path()).unwrap(), contents);
        }
    }
}
