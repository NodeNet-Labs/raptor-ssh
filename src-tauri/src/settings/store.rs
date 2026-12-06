//! The one in-memory copy of the settings, kept in step with the file.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::{Error, LoadStatus, Settings};

pub struct SettingsStore {
    path: PathBuf,
    settings: Mutex<Settings>,
    /// Shown to the user, e.g. "settings were corrupt and have been reset".
    warning: Option<String>,
    /// Set when the settings file can't safely be written (unknown location,
    /// or written by a newer version). Edits are refused instead of
    /// overwriting it.
    read_only: bool,
    /// A corrupt file was moved aside and the settings started fresh.
    recovered: bool,
    /// The last save failed, so the file is behind the in-memory settings.
    /// Only touched while the settings lock is held.
    unsaved: AtomicBool,
}

/// What [`SettingsStore::sync`] did.
pub struct Synced<'a> {
    /// The settings, still locked.
    pub settings: MutexGuard<'a, Settings>,
    /// Whether the change function changed them.
    pub changed: bool,
    /// `Ok` if the file is up to date, including when nothing needed saving.
    pub saved: io::Result<()>,
}

impl SettingsStore {
    /// Load the settings from `path`, usually [`Settings::default_path`].
    /// Never fails: problems become the [`warning`](Self::warning), and
    /// leave the store read-only if the file mustn't be overwritten.
    pub fn open(path: io::Result<PathBuf>) -> Self {
        let path = match path {
            Ok(path) => path,
            Err(e) => {
                return Self::new(
                    PathBuf::new(),
                    Settings::default(),
                    Some(e.to_string()),
                    true,
                );
            }
        };
        match Settings::load(&path) {
            Ok((settings, LoadStatus::Loaded | LoadStatus::Missing)) => {
                Self::new(path, settings, None, false)
            }
            Ok((settings, LoadStatus::Repaired { dropped, backup })) => {
                let warning = format!(
                    "Some entries in your settings file were invalid and were left out: {}. \
                     The file as it was is copied to {}.",
                    dropped.join("; "),
                    backup.display()
                );
                // Save the repaired settings on the next sync, so the backup
                // and the warning happen once rather than on every launch.
                let store = Self::new(path, settings, Some(warning), false);
                store.unsaved.store(true, Ordering::Relaxed);
                store
            }
            Ok((settings, LoadStatus::Recovered { backup, reason })) => {
                let warning = format!(
                    "Your settings file couldn't be read ({reason}). It was moved to {} \
                     and Raptor SSH started with fresh settings.",
                    backup.display()
                );
                Self {
                    recovered: true,
                    ..Self::new(path, settings, Some(warning), false)
                }
            }
            Err(e) => {
                let warning = format!(
                    "Couldn't load settings from {}: {e}. Changes won't be saved.",
                    path.display()
                );
                Self::new(path, Settings::default(), Some(warning), true)
            }
        }
    }

    fn new(path: PathBuf, settings: Settings, warning: Option<String>, read_only: bool) -> Self {
        Self {
            path,
            settings: Mutex::new(settings),
            warning,
            read_only,
            recovered: false,
            unsaved: AtomicBool::new(false),
        }
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn was_recovered(&self) -> bool {
        self.recovered
    }

    pub fn read<T>(&self, f: impl FnOnce(&Settings) -> T) -> T {
        f(&self.lock())
    }

    /// Apply `edit` to a copy of the settings and save it; the in-memory
    /// settings only change if both succeed. Returns them still locked, so
    /// the caller can act on the new state before anyone else changes it.
    pub fn update(
        &self,
        edit: impl FnOnce(&mut Settings) -> Result<(), Error>,
    ) -> Result<MutexGuard<'_, Settings>, String> {
        if self.read_only {
            return Err(self
                .warning
                .clone()
                .unwrap_or_else(|| "settings are read-only".into()));
        }
        let mut settings = self.lock();
        let mut next = settings.clone();
        edit(&mut next).map_err(|e| e.to_string())?;
        next.save(&self.path)
            .map_err(|e| format!("couldn't save settings: {e}"))?;
        self.unsaved.store(false, Ordering::Relaxed);
        *settings = next;
        Ok(settings)
    }

    /// Change the settings in place with `f`, which returns whether it
    /// changed anything, and save them if it did. The in-memory change is
    /// kept even if the save fails; the save is retried on the next call.
    pub fn sync(&self, f: impl FnOnce(&mut Settings) -> bool) -> Synced<'_> {
        let mut settings = self.lock();
        let changed = f(&mut settings);
        let saved = if (changed || self.unsaved.load(Ordering::Relaxed)) && !self.read_only {
            let saved = settings.save(&self.path);
            self.unsaved.store(saved.is_err(), Ordering::Relaxed);
            saved
        } else {
            Ok(())
        };
        Synced {
            settings,
            changed,
            saved,
        }
    }

    /// Lock, ignoring poisoning: a panic elsewhere shouldn't brick the app.
    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn update_is_refused_when_read_only_and_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let contents = r#"{ "version": 99 }"#;
        fs::write(&path, contents).unwrap();

        let store = SettingsStore::open(Ok(path.clone()));
        assert!(store.is_read_only());
        assert!(
            store
                .update(|s| {
                    s.hide_include_prompt = true;
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }

    #[test]
    fn failed_edit_changes_neither_memory_nor_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::open(Ok(path.clone()));

        let result = store.update(|s| {
            s.hide_include_prompt = true;
            Err(Error::Invalid("rejected".into()))
        });
        assert_eq!(result.err().as_deref(), Some("rejected"));
        assert!(!store.read(|s| s.hide_include_prompt));
        assert!(!path.exists());
    }

    #[test]
    fn failed_save_is_retried_on_the_next_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::open(Ok(path.clone()));

        // A directory where the file should be makes every save fail.
        fs::create_dir(&path).unwrap();
        let synced = store.sync(|s| {
            s.hide_include_prompt = true;
            true
        });
        assert!(synced.saved.is_err());
        drop(synced);

        fs::remove_dir(&path).unwrap();
        assert!(store.sync(|_| false).saved.is_ok());
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains(r#""hide_include_prompt": true"#)
        );
    }
}
