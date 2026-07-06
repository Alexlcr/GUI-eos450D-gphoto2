use crate::camera::ShotConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedSequence {
    pub name: String,
    pub shots: Vec<ShotConfig>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AppConfig {
    pub manual_save_dir: Option<String>,
    pub sequence_save_dir: Option<String>,
    pub interval_save_dir: Option<String>,
    #[serde(default)]
    pub saved_sequences: Vec<SavedSequence>,
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Dossier de configuration introuvable: {e}"))?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Impossible de créer le dossier de configuration: {e}"))?;
    Ok(dir.join("config.json"))
}

pub fn load(app: &AppHandle) -> Result<AppConfig, String> {
    let path = config_path(app)?;
    if !path.exists() {
        return Ok(AppConfig::default());
    }
    let data = fs::read_to_string(&path).map_err(|e| format!("Lecture de la config impossible: {e}"))?;
    serde_json::from_str(&data).map_err(|e| format!("Fichier de configuration invalide: {e}"))
}

pub fn save(app: &AppHandle, config: &AppConfig) -> Result<(), String> {
    let path = config_path(app)?;
    let data = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Sérialisation de la configuration impossible: {e}"))?;
    fs::write(&path, data).map_err(|e| format!("Écriture de la configuration impossible: {e}"))
}
