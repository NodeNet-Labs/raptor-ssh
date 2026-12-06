//! Rules for the configured keys in the settings: what a valid key
//! configuration is, and adding, updating and removing one.

use std::path::PathBuf;

use crate::inventory::{Fetched, live_keys};
use crate::settings::{ConfiguredKey, Error, KeyConfig, Settings};
use raptor_agents::SshKey;

/// ssh_config keywords (lowercase) that have a dedicated field or are always
/// written by the app, so they may not be set through [`KeyConfig::options`].
const RESERVED_OPTIONS: &[&str] = &[
    "host",
    "match",
    "hostname",
    "port",
    "user",
    "identityfile",
    "identitiesonly",
    "identityagent",
];

impl Settings {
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
    ) -> Result<(), Error> {
        if !is_token(&key.fingerprint) {
            return Err(Error::Invalid(
                "key fingerprint must be a single word".into(),
            ));
        }
        config.normalize();
        config.validate()?;

        let stem = config.file_stem();
        for other in self
            .keys
            .iter()
            .filter(|k| k.key.fingerprint != key.fingerprint)
        {
            if other.config.file_stem() == stem {
                return Err(Error::NameTaken {
                    name: config.name,
                    used_by: other.config.name.clone(),
                });
            }
            if other.config.host.eq_ignore_ascii_case(&config.host) {
                return Err(Error::HostTaken {
                    host: config.host,
                    used_by: other.config.name.clone(),
                });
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

    pub fn unconfigure_key(&mut self, fingerprint: &str) -> Result<(), Error> {
        let index = self
            .keys
            .iter()
            .position(|k| k.key.fingerprint == fingerprint)
            .ok_or_else(|| Error::KeyNotFound(fingerprint.to_owned()))?;
        self.keys.remove(index);
        Ok(())
    }

    /// Fold a socket check into the configured keys: those online get their
    /// stored key copy and `last_socket` updated. Unconfigured keys are never
    /// saved. Returns whether anything changed, so callers only write the
    /// file when needed.
    pub fn update_from(&mut self, fetched: &Fetched) -> bool {
        let mut changed = false;
        let live = live_keys(fetched);
        for configured in &mut self.keys {
            let Some((key, refs)) = live
                .iter()
                .find(|(key, _)| key.fingerprint == configured.key.fingerprint)
            else {
                continue;
            };
            if configured.key != *key {
                configured.key = key.clone();
                changed = true;
            }
            let first = Some(refs[0].path.clone());
            if configured.last_socket != first {
                configured.last_socket = first;
                changed = true;
            }
        }
        changed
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

    fn validate(&self) -> Result<(), Error> {
        let invalid = |msg: String| Err(Error::Invalid(msg));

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

/// Non-empty, no whitespace or control characters.
fn is_token(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::testutil::{fetched, result, settings_with, sock};
    use crate::inventory::{FetchOutcome, SocketKind};
    use crate::settings::testutil::{config, key, sample};
    use std::path::Path;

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
        s.configure_key(key("a", None), None, cfg).unwrap();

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
            let e = s
                .configure_key(key("a", None), None, cfg.clone())
                .unwrap_err();
            assert!(matches!(e, Error::Invalid(_)), "{cfg:?}: {e:?}");
        }
        assert!(s.keys.is_empty());
    }

    #[test]
    fn configure_rejects_clashing_names_and_hosts() {
        let mut s = sample(); // "Work GitHub" / "github-work"
        let e = s
            .configure_key(key("b", None), None, config("work-github", "other"))
            .unwrap_err();
        assert!(matches!(e, Error::NameTaken { .. }), "{e:?}");
        let e = s
            .configure_key(key("b", None), None, config("Other", "GitHub-Work"))
            .unwrap_err();
        assert!(matches!(e, Error::HostTaken { .. }), "{e:?}");

        // Re-saving the same key with its own name and host is fine.
        s.configure_key(key("a", None), None, config("Work GitHub", "github-work"))
            .unwrap();
    }

    #[test]
    fn reconfigure_updates_in_place_and_keeps_last_socket() {
        let mut s = sample();
        let updated = SshKey {
            comment: Some("new comment".into()),
            ..key("a", None)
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

    #[test]
    fn online_configured_keys_update_their_copy() {
        let mut s = settings_with(&[sock("A", "/a.sock"), sock("B", "/b.sock")]);
        s.configure_key(
            key("x", Some("old")),
            Some("/a.sock".into()),
            config("Work", "work"),
        )
        .unwrap();

        // Now only in B, with a new comment.
        let f = fetched(vec![
            result(
                sock("A", "/a.sock"),
                SocketKind::Custom,
                FetchOutcome::Offline,
            ),
            result(
                sock("B", "/b.sock"),
                SocketKind::Custom,
                FetchOutcome::Online(vec![key("x", Some("new"))]),
            ),
        ]);
        let changed = s.update_from(&f);

        assert!(changed);
        assert_eq!(s.keys[0].key.comment.as_deref(), Some("new"));
        assert_eq!(s.keys[0].last_socket.as_deref(), Some(Path::new("/b.sock")));
        assert!(!s.update_from(&f));
    }
}
