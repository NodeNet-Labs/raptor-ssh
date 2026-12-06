//! Reading and writing `settings.json`.

use std::io;
use std::path::PathBuf;

use super::Settings;
use crate::files::SettingsFile;
use raptor_agents::AgentSocket;

impl Settings {
    /// `<config dir>/raptor-ssh/settings.json`; `None` if there is no config dir.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("raptor-ssh").join("settings.json"))
    }

    /// Load the settings from `path`, with a warning for the user if they had
    /// to be reset. Fails only if the file can't be read and can't be moved
    /// aside either.
    pub fn open(path: PathBuf) -> Result<(Self, Option<String>), String> {
        Self::load(SettingsFile::new(path.clone()))
            .map_err(|e| format!("Couldn't load settings from {}: {e}", path.display()))
    }

    /// A missing file gives the defaults. A file that can't be read or won't
    /// parse is backed up so the defaults can be saved in its place without
    /// losing it.
    fn load(file: SettingsFile) -> io::Result<(Self, Option<String>)> {
        let parsed = match file.read() {
            Ok(Some(bytes)) => serde_json::from_slice::<Self>(&bytes).map_err(|e| e.to_string()),
            Ok(None) => return Ok((Self::empty(file), None)),
            Err(e) => Err(e.to_string()),
        };
        match parsed {
            Ok(mut settings) => {
                // Older versions saved the built-in locations they had found.
                settings
                    .sockets
                    .retain(|s| !AgentSocket::is_builtin(&s.path));
                Ok((Self { file, ..settings }, None))
            }
            Err(e) => {
                let backup = file.backup()?;
                let warning = format!(
                    "Your settings file couldn't be read ({e}). It was moved to {} and your \
                     settings were reset.",
                    backup.display()
                );
                Ok((Self::empty(file), Some(warning)))
            }
        }
    }

    /// The defaults, to be saved to `file`.
    fn empty(file: SettingsFile) -> Self {
        Self {
            file,
            ..Self::default()
        }
    }

    /// Write the file, unless it already holds exactly these settings.
    pub fn save(&self) -> Result<(), String> {
        let mut json = serde_json::to_vec_pretty(self).expect("settings serialize to JSON");
        json.push(b'\n');
        self.file
            .save(&json)
            .map_err(|e| format!("Couldn't save settings: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::with_suffix;
    use crate::settings::testutil::{self, config, sample};
    use std::fs;

    #[test]
    fn missing_file_gives_defaults_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (settings, warning) = Settings::open(path.clone()).unwrap();
        assert_eq!(settings, Settings::empty(SettingsFile::new(path.clone())));
        assert_eq!(warning, None);
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");
        let mut settings = sample();
        settings.file = SettingsFile::new(path.clone());
        settings.save().unwrap();

        assert!(!with_suffix(&path, ".tmp").exists());
        let (loaded, warning) = Settings::open(path).unwrap();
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

        let (settings, warning) = Settings::open(path).unwrap();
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

        let (settings, _) = Settings::open(path).unwrap();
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

            let (settings, warning) = Settings::open(path.clone()).unwrap();
            assert_eq!(
                settings,
                Settings::empty(SettingsFile::new(path.clone())),
                "{contents:?}"
            );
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

    #[test]
    fn unreadable_file_that_cannot_be_moved_is_an_error() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();

        let opened = Settings::open(path);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(opened.is_err());
    }
}
