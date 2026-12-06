//! The app's state and behaviour, independent of Tauri.
//!
//! Every refresh (launch and window focus when enabled in the settings, the
//! Refresh button, socket edits) sends [`AppEvent::RefreshStarted`] when it
//! begins checking sockets and ends by sending [`AppEvent::Snapshot`] with
//! the new [`Snapshot`]. Methods also return the snapshot directly.
//!
//! With the launch check off, the app starts from [`inventory::unchecked`]
//! and contacts no agent until something asks for a refresh.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use crate::agent::SshKey;
use crate::inventory::{self, Fetched, Snapshot};
use crate::output::{self, Layout, OutputStatus};
use crate::settings::{Settings, SettingsStore};

/// Focus refreshes are skipped if the last refresh finished this recently.
const FOCUS_DEBOUNCE: Duration = Duration::from_secs(2);

pub enum AppEvent<'a> {
    /// A socket check began (not sent for re-merges); the next
    /// [`AppEvent::Snapshot`] marks its end.
    RefreshStarted,
    Snapshot(&'a Snapshot),
}

pub type EventSink = Box<dyn Fn(AppEvent<'_>) + Send + Sync>;

pub struct App {
    settings: SettingsStore,
    live: Mutex<Live>,
    /// Held for the whole of a refresh or re-merge so they never interleave
    /// (an older result can't overwrite a newer one). Holds the time the last
    /// socket check finished, for the focus debounce.
    refresh_lock: Mutex<Option<Instant>>,
    /// Where the generated ssh files go; `None` if home is unknown.
    layout: Option<Layout>,
    /// Off while settings are read-only, and after a reset of corrupt
    /// settings until the user's first change: generating from empty
    /// defaults would delete every Host block and .pub file.
    generate_enabled: AtomicBool,
    /// Last failure writing the generated files.
    output_error: Mutex<Option<String>>,
    /// Sent while the refresh lock is held, so events arrive in order.
    emit: EventSink,
}

#[derive(Default)]
struct Live {
    /// Last socket check results, re-used when only key settings change.
    /// `None` until the first check.
    fetched: Option<Fetched>,
    /// `None` until the launch refresh finishes (or the unchecked snapshot
    /// is shown), so the UI can tell "loading" from "not checked".
    snapshot: Option<Snapshot>,
}

impl App {
    pub fn open(
        settings_path: io::Result<PathBuf>,
        layout: Option<Layout>,
        emit: EventSink,
    ) -> Self {
        let settings = SettingsStore::open(settings_path);
        let generate_enabled = !settings.is_read_only() && !settings.was_recovered();
        let app = Self {
            settings,
            live: Mutex::new(Live::default()),
            refresh_lock: Mutex::new(None),
            layout,
            generate_enabled: AtomicBool::new(generate_enabled),
            output_error: Mutex::new(None),
            emit,
        };
        // Recreate the files in case they were deleted by hand.
        app.settings.read(|settings| app.generate(settings));
        app
    }

    /// `None` while the launch refresh is still running.
    pub fn snapshot(&self) -> Option<Snapshot> {
        lock(&self.live).snapshot.clone()
    }

    /// A problem loading the settings file, to show once at startup.
    pub fn settings_warning(&self) -> Option<&str> {
        self.settings.warning()
    }

    pub fn layout(&self) -> Option<&Layout> {
        self.layout.as_ref()
    }

    pub fn refresh_on_launch(&self) -> bool {
        self.settings.read(|s| s.refresh_on_launch)
    }

    pub fn refresh_on_focus(&self) -> bool {
        self.settings.read(|s| s.refresh_on_focus)
    }

    /// Check all sockets, merge, save if needed, store and emit. Blocking.
    pub fn refresh(&self) -> Snapshot {
        let mut last = lock(&self.refresh_lock);
        let snapshot = self.fetch_and_apply();
        *last = Some(Instant::now());
        snapshot
    }

    /// Refresh unless one is running or one finished within [`FOCUS_DEBOUNCE`].
    pub fn refresh_if_idle(&self) {
        let mut last = match self.refresh_lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        if last.is_some_and(|t| t.elapsed() < FOCUS_DEBOUNCE) {
            return;
        }
        self.fetch_and_apply();
        *last = Some(Instant::now());
    }

    /// Re-merge the last socket results without touching the sockets; used
    /// after key and app settings change, so the UI updates instantly. If
    /// the agents haven't been checked yet, they still aren't.
    pub fn remerge(&self) -> Snapshot {
        let _guard = lock(&self.refresh_lock);
        let fetched = lock(&self.live).fetched.clone();
        match fetched {
            Some(fetched) => self.apply(fetched),
            None => self.apply_unchecked(),
        }
    }

    /// Show the saved keys without checking any socket. Used at launch when
    /// the launch refresh is off.
    pub fn show_unchecked(&self) {
        let _guard = lock(&self.refresh_lock);
        self.apply_unchecked();
    }

    /// Caller must hold `refresh_lock`.
    fn apply_unchecked(&self) -> Snapshot {
        let snapshot = self.settings.read(|settings| {
            let mut snapshot = inventory::unchecked(settings);
            self.annotate(&mut snapshot, settings);
            snapshot
        });
        *lock(&self.live) = Live {
            fetched: None,
            snapshot: Some(snapshot.clone()),
        };
        (self.emit)(AppEvent::Snapshot(&snapshot));
        snapshot
    }

    /// Caller must hold `refresh_lock`.
    fn fetch_and_apply(&self) -> Snapshot {
        (self.emit)(AppEvent::RefreshStarted);
        // Settings lock is released before any socket I/O.
        let targets = self.settings.read(inventory::current_targets);
        let fetched = inventory::fetch_all(targets);
        self.apply(fetched)
    }

    /// Caller must hold `refresh_lock`.
    fn apply(&self, fetched: Fetched) -> Snapshot {
        let snapshot = {
            let (settings, mut snapshot, saved) = self
                .settings
                .sync(|settings| inventory::merge(settings, &fetched));
            if saved {
                // A key's comment or socket may have changed: regenerate.
                self.generate(&settings);
            }
            self.annotate(&mut snapshot, &settings);
            snapshot
        };
        *lock(&self.live) = Live {
            fetched: Some(fetched),
            snapshot: Some(snapshot.clone()),
        };
        (self.emit)(AppEvent::Snapshot(&snapshot));
        snapshot
    }

    /// Apply `f` to a copy of the settings and save it (see
    /// [`SettingsStore::update`]), then regenerate the ssh files.
    pub fn update_settings(
        &self,
        f: impl FnOnce(&mut Settings) -> io::Result<()>,
    ) -> Result<(), String> {
        let settings = self.settings.update(f)?;
        self.generate_enabled.store(true, Ordering::Relaxed);
        self.generate(&settings);
        Ok(())
    }

    /// Write `~/.ssh/raptor-ssh/` from `settings`, recording any error for
    /// the UI. Callers hold the settings lock, so writes never interleave.
    fn generate(&self, settings: &Settings) {
        if !self.generate_enabled.load(Ordering::Relaxed) {
            return;
        }
        let Some(layout) = &self.layout else { return };
        let result = output::write(&output::render(settings, layout), layout);
        *lock(&self.output_error) = result
            .err()
            .map(|e| format!("Couldn't write {}: {e}", layout.display(&layout.dir)));
    }

    /// Fill in the parts of the snapshot that come from the generated files.
    fn annotate(&self, snapshot: &mut Snapshot, settings: &Settings) {
        let Some(layout) = &self.layout else {
            snapshot.output = OutputStatus {
                error: Some(
                    "Couldn't find your home folder, so no ssh files can be written.".into(),
                ),
                hide_include_prompt: settings.hide_include_prompt,
                ..Default::default()
            };
            return;
        };
        for view in &mut snapshot.keys {
            view.pub_path = view
                .config
                .as_ref()
                .map(|c| layout.display(&layout.pub_path(&c.file_stem())));
        }
        snapshot.output = OutputStatus {
            config_path: layout.display(&layout.config_path()),
            include_line: layout.include_line(),
            included: output::include_status(layout),
            error: lock(&self.output_error).clone(),
            hide_include_prompt: settings.hide_include_prompt,
        };
    }

    /// A key to configure: the saved copy if configured, else the live one
    /// (with the socket it's on).
    pub fn find_key(&self, fingerprint: &str) -> Option<(SshKey, Option<PathBuf>)> {
        if let Some(key) = self
            .settings
            .read(|s| s.key(fingerprint).map(|c| c.key.clone()))
        {
            return Some((key, None));
        }
        lock(&self.live)
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.keys)
            .find(|k| k.key.fingerprint == fingerprint)
            .map(|k| (k.key.clone(), k.sockets.first().map(|s| s.path.clone())))
    }
}

/// Lock, ignoring poisoning: a panic elsewhere shouldn't brick the app.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}
