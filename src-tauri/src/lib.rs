pub mod agent;
mod app;
mod commands;
mod fsutil;
pub mod inventory;
mod keys;
pub mod output;
pub mod settings;
mod sockets;

use tauri::{Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            app.manage(commands::open_app(app.handle().clone()));
            commands::on_launch(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                commands::on_focus(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_settings_warning,
            commands::refresh,
            commands::add_socket,
            commands::update_socket,
            commands::set_socket_enabled,
            commands::remove_socket,
            commands::set_include_env_socket,
            commands::configure_key,
            commands::unconfigure_key,
            commands::set_hide_include_prompt,
            commands::set_refresh_on_launch,
            commands::set_refresh_on_focus,
            commands::add_include,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
