//! Raptor SSH's state and behaviour, independent of Tauri: the settings, the
//! generated ssh files, and [`App`], which every command goes through.

mod app;
mod files;
mod inventory;
mod output;
mod settings;

pub use app::{App, AppEvent, Snapshot};
pub use output::{IncludeOutcome, Layout};
pub use settings::{KeyConfig, Settings};
