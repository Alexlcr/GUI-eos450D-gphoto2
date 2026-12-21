// Empêche l'ouverture d'une console supplémentaire sous Windows (sans effet sur Linux).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
mod diagnostics;
mod commands;
mod config;
mod viewer;

use camera::CameraHandle;

fn main() {
    diagnostics::init();
    // Le chargement du pilote libgphoto2 patché (variable CAMLIBS, cf.
    // camlibs/ et packaging/) est assuré par CameraHandle::new, unique
    // point d'initialisation de gphoto2 — y compris pour les exemples.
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
            commands::focus_available,
            commands::flash_available,
            commands::popup_flash,
            commands::set_autofocus,
            commands::frontend_diagnostic,
            commands::frontend_command_timing,
            commands::stop_live_view,
            commands::capture_single,
            commands::run_sequence,
            commands::run_intervalometer,
            commands::stop_running,
            commands::viewer_list_images,
            commands::viewer_get_preview,
            commands::viewer_get_thumbnail,
            commands::load_config,
            commands::save_config,
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de l'application Tauri");
}
