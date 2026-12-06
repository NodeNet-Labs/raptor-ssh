mod commands;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let (raptor, warning) = commands::open_app()?;
            app.manage(raptor);
            app.manage(warning);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_view,
            commands::get_settings_warning,
            commands::refresh,
            commands::add_socket,
            commands::remove_socket,
            commands::configure_key,
            commands::unconfigure_key,
            commands::set_prefs,
            commands::add_include,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
