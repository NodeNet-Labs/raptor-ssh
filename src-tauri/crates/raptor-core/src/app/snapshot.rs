//! Everything the UI needs to render, sent to the frontend as JSON.

use serde::Serialize;

use crate::inventory::{Inventory, KeyView, SocketView};
use crate::output::{self, Layout, OutputStatus};
use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub sockets: Vec<SocketView>,
    /// Configured keys (by name), then unconfigured live keys (in agent order).
    pub keys: Vec<KeyCard>,
    /// Unix seconds of the last socket check; `None` if the agents haven't
    /// been checked yet.
    pub refreshed_at: Option<u64>,
    /// Current value of the setting; the env socket is absent when false.
    pub include_env_socket: bool,
    /// Current values of the automatic refresh settings.
    pub refresh_on_launch: bool,
    pub refresh_on_focus: bool,
    /// Generated files and `~/.ssh/config` status.
    pub output: OutputStatus,
}

/// A key as listed, plus where its `.pub` file is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyCard {
    #[serde(flatten)]
    pub view: KeyView,
    /// For configured keys: `~/.ssh/raptor-ssh/keys/<name>.pub`.
    pub pub_path: Option<String>,
}

/// `layout` is `None` if the home folder is unknown; `error` is the last
/// failure saving the settings or writing the generated files.
pub fn build(
    settings: &Settings,
    inventory: Inventory,
    layout: Option<&Layout>,
    error: Option<String>,
) -> Snapshot {
    let pub_path = |view: &KeyView| {
        let layout = layout?;
        let config = view.config.as_ref()?;
        Some(layout.display(&layout.pub_path(&config.file_stem())))
    };
    let keys = inventory
        .keys
        .into_iter()
        .map(|view| KeyCard {
            pub_path: pub_path(&view),
            view,
        })
        .collect();
    Snapshot {
        sockets: inventory.sockets,
        keys,
        refreshed_at: inventory.refreshed_at,
        include_env_socket: settings.include_env_socket,
        refresh_on_launch: settings.refresh_on_launch,
        refresh_on_focus: settings.refresh_on_focus,
        output: output_status(settings, layout, error),
    }
}

fn output_status(
    settings: &Settings,
    layout: Option<&Layout>,
    error: Option<String>,
) -> OutputStatus {
    let Some(layout) = layout else {
        return OutputStatus {
            error: Some("Couldn't find your home folder, so no ssh files can be written.".into()),
            hide_include_prompt: settings.hide_include_prompt,
            ..Default::default()
        };
    };
    OutputStatus {
        config_path: layout.display(&layout.config_path()),
        include_line: layout.include_line(),
        included: output::include_status(layout),
        error,
        hide_include_prompt: settings.hide_include_prompt,
    }
}
