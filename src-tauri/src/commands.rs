use crate::camera::{CameraHandle, CameraInfo, ConfigChoice, ConfigChoices, IntervalometerParams, ShotConfig};
use crate::config::{self, AppConfig};
use crate::viewer;
use std::collections::HashMap;
use tauri::{AppHandle, State};

/// Exécute un travail bloquant (I/O disque, décodage RAW) hors du thread
/// async de Tauri, pour ne jamais figer l'interface.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| format!("Tâche interrompue: {e}"))?
}

#[tauri::command]
pub async fn connect_camera(state: State<'_, CameraHandle>) -> Result<CameraInfo, String> {
    state.connect().await
}

#[tauri::command]
pub async fn disconnect_camera(state: State<'_, CameraHandle>) -> Result<(), String> {
    state.disconnect().await
}

#[tauri::command]
pub async fn get_config_choices(state: State<'_, CameraHandle>) -> Result<ConfigChoices, String> {
    state.get_config_choices().await
}

#[tauri::command]
pub async fn get_advanced_config_choices(
    state: State<'_, CameraHandle>,
) -> Result<HashMap<String, ConfigChoice>, String> {
    state.get_advanced_config_choices().await
}

#[tauri::command]
pub async fn set_config(
    state: State<'_, CameraHandle>,
    name: String,
    value: String,
) -> Result<(), String> {
    state.set_config(name, value).await
}

#[tauri::command]
pub async fn capture_preview_frame(state: State<'_, CameraHandle>) -> Result<String, String> {
    state.capture_preview_frame().await
}

#[tauri::command]
pub async fn stop_live_view(state: State<'_, CameraHandle>) -> Result<(), String> {
    state.stop_live_view().await
}

#[tauri::command]
pub async fn capture_single(
    state: State<'_, CameraHandle>,
    save_dir: String,
    bulb_secs: Option<u64>,
) -> Result<String, String> {
    state.capture_single(save_dir, bulb_secs).await
}

#[tauri::command]
pub async fn run_sequence(
    state: State<'_, CameraHandle>,
    app: AppHandle,
    shots: Vec<ShotConfig>,
    save_dir: String,
) -> Result<(), String> {
    state.run_sequence(shots, save_dir, app).await
}

#[tauri::command]
pub async fn run_intervalometer(
    state: State<'_, CameraHandle>,
    app: AppHandle,
    params: IntervalometerParams,
) -> Result<(), String> {
    state.run_intervalometer(params, app).await
}

#[tauri::command]
pub fn stop_running(state: State<'_, CameraHandle>) -> Result<(), String> {
    state.stop_running();
    Ok(())
}

// --- Visualiseur d'images ---
// Indépendant du thread caméra: le visualiseur reste utilisable pendant
// une séquence ou une pose (seul le CPU est partagé, pas l'USB).

#[tauri::command]
pub async fn viewer_list_images(dir: String) -> Result<Vec<viewer::ImageEntry>, String> {
    blocking(move || viewer::list_images(&dir)).await
}

#[tauri::command]
pub async fn viewer_get_preview(path: String, raw_mode: bool) -> Result<String, String> {
    blocking(move || {
        if raw_mode {
            viewer::raw_render_base64(&path)
        } else {
            viewer::preview_base64(&path)
        }
    })
    .await
}

#[tauri::command]
pub async fn viewer_get_thumbnail(path: String) -> Result<String, String> {
    blocking(move || viewer::thumbnail_base64(&path)).await
}

#[tauri::command]
pub fn load_config(app: AppHandle) -> Result<AppConfig, String> {
    config::load(&app)
}

#[tauri::command]
pub fn save_config(app: AppHandle, config: AppConfig) -> Result<(), String> {
    config::save(&app, &config)
}
