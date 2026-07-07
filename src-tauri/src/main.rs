// Empêche l'ouverture d'une console supplémentaire sous Windows (sans effet sur Linux).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
mod commands;
mod config;

use camera::CameraHandle;

fn main() {
    // Fait charger le pilote libgphoto2 patché (cf. camlibs/ et
    // packaging/libgphoto2-*.patch) par le contexte gphoto2 interne comme
    // par les sous-processus. Doit être défini avant toute initialisation
    // de gphoto2.
    if let Some(dir) = camera::patched_camlibs_dir() {
        std::env::set_var("CAMLIBS", dir);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(CameraHandle::new())
        .invoke_handler(tauri::generate_handler![
            commands::connect_camera,
            commands::disconnect_camera,
            commands::get_config_choices,
            commands::get_advanced_config_choices,
            commands::set_config,
            commands::capture_preview_frame,
            commands::stop_live_view,
            commands::capture_single,
            commands::run_sequence,
            commands::run_intervalometer,
            commands::stop_running,
            commands::load_config,
            commands::save_config,
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de l'application Tauri");
}
