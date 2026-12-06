//! The one in-memory copy of the settings, kept in step with the file.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::{Error, Settings};

pub struct SettingsStore {
    /// `None` when the settings can't be saved this session: there is no
    /// config dir, or the file couldn't be read and mustn't be overwritten.
    path: Option<PathBuf>,
    settings: Mutex<Settings>,
    /// Shown to the user, e.g. "the settings file couldn't be read".
    warning: Option<String>,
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
    /// turn saving off if the file mustn't be overwritten.
    pub fn open(path: Option<PathBuf>) -> Self {
        let (path, settings, warning) = match path {
            None => (
                None,
                Settings::default(),
                Some(
                    "Couldn't find your config folder, so Raptor SSH can't save its settings \
                     or change your ssh files."
                        .to_owned(),
                ),
            ),
            Some(path) => match Settings::load(&path) {
                Ok((settings, warning)) => (Some(path), settings, warning),
                Err(e) => {
                    let warning = format!(
                        "Couldn't load settings from {}: {e}. Raptor SSH won't change it or \
                         your ssh files.",
                        path.display()
                    );
                    (None, Settings::default(), Some(warning))
                }
            },
        };
        Self {
            path,
            settings: Mutex::new(settings),
            warning,
            unsaved: AtomicBool::new(false),
        }
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// False when the settings in memory are defaults standing in for a file
    /// that couldn't be loaded: generating the ssh files from them would
    /// empty them.
    pub fn can_save(&self) -> bool {
        self.path.is_some()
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
        let Some(path) = &self.path else {
            // Saving is only off when there is a warning saying why.
            return Err(self.warning.clone().unwrap_or_default());
        };
        let mut settings = self.lock();
        let mut next = settings.clone();
        edit(&mut next).map_err(|e| e.to_string())?;
        next.save(path)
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
        let saved = match &self.path {
            Some(path) if changed || self.unsaved.load(Ordering::Relaxed) => {
                let saved = settings.save(path);
                self.unsaved.store(saved.is_err(), Ordering::Relaxed);
                saved
            }
            _ => Ok(()),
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
    fn failed_edit_changes_neither_memory_nor_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::open(Some(path.clone()));

        let result = store.update(|s| {
            s.prefs.hide_include_prompt = true;
            Err(Error::Invalid("rejected".into()))
        });
        assert_eq!(result.err().as_deref(), Some("rejected"));
        assert!(!store.read(|s| s.prefs.hide_include_prompt));
        assert!(!path.exists());
    }

    #[test]
    fn failed_save_is_retried_on_the_next_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::open(Some(path.clone()));

        // A directory where the file should be makes every save fail.
        fs::create_dir(&path).unwrap();
        let synced = store.sync(|s| {
            s.prefs.hide_include_prompt = true;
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
