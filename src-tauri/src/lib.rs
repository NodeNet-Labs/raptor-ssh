//! Raptor SSH: settings are the only saved state; the ssh config and `.pub`
//! files are rendered from them, and agent sockets are rescanned on demand.
//! See ARCHITECTURE.md. Unix only (macOS and Linux).
//!
//! `agent`, `app`, `discovery`, `settings` and `sshconfig` are the core and
//! never import `tauri`; `commands` and `run` are the only Tauri glue.

pub mod agent;
pub mod app;
pub mod discovery;
pub mod settings;
pub mod sshconfig;

mod commands;

use tauri::Manager;

use crate::app::App;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let paths = app.path();
            let settings_path = paths.config_dir()?.join("raptor-ssh/settings.json");
            let env = std::env::vars().collect();
            app.manage(App::open(settings_path, paths.home_dir()?, env));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::scan,
            commands::save_key,
            commands::remove_key,
            commands::put_host,
            commands::remove_host,
            commands::set_extra_socket_paths,
            commands::install_include,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
