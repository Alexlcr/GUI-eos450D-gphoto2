// Test manuel de la pose bulb sans passer par l'interface Tauri complète:
// capture en RAM interne dans la session gphoto2 interne (événements PTP),
// image téléchargée directement sur l'ordinateur.
// Usage: cargo run --example test_bulb -- <dossier> <secondes> [annuler_après_secondes]
#[path = "../src/camera.rs"]
mod camera;

use std::sync::Arc;

#[tokio::main]
async fn main() {
    let save_dir = std::env::args().nth(1).unwrap_or_else(|| "/tmp".to_string());
    let secs: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let cancel_after: Option<u64> = std::env::args().nth(3).and_then(|s| s.parse().ok());

    let handle = Arc::new(camera::CameraHandle::new());
    match handle.connect().await {
        Ok(info) => println!("Connecté: {} ({})", info.model, info.port),
        Err(e) => {
            println!("Erreur connexion: {e}");
            return;
        }
    }
    if let Some(after) = cancel_after {
        let h = handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(after));
            println!("→ Annulation de la pose après {after}s");
            h.stop_running();
        });
    }
    println!("Pose bulb de {secs}s vers {save_dir}…");
    let start = std::time::Instant::now();
    match handle.capture_single(save_dir, Some(secs)).await {
        Ok(path) => println!("OK en {:.1}s: {path}", start.elapsed().as_secs_f32()),
        Err(e) => println!("Erreur bulb: {e}"),
    }
}
