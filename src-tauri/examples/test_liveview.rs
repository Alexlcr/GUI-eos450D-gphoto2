// Test manuel du live view: capture plusieurs frames de prévisualisation
// réelles depuis le Canon EOS 450D et enregistre la première sur disque
// pour vérification visuelle.
#[path = "../src/camera.rs"]
mod camera;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::time::Instant;

#[tokio::main]
async fn main() {
    let handle = camera::CameraHandle::new();
    let info = match handle.connect().await {
        Ok(info) => info,
        Err(e) => {
            println!("Erreur connexion: {e}");
            return;
        }
    };
    println!("Connecté: {} ({})", info.model, info.port);

    let mut sizes = Vec::new();
    let start = Instant::now();
    for i in 0..10 {
        match handle.capture_preview_frame().await {
            Ok(b64) => {
                let bytes = STANDARD.decode(&b64).unwrap_or_default();
                sizes.push(bytes.len());
                if i == 0 {
                    std::fs::write("/tmp/liveview_frame.jpg", &bytes)
                        .expect("écriture du fichier de test");
                }
            }
            Err(e) => {
                println!("Erreur frame {i}: {e}");
            }
        }
    }
    let elapsed = start.elapsed();
    println!(
        "{} frames capturées en {:.2?} ({:.1} fps) — tailles: {:?}",
        sizes.len(),
        elapsed,
        sizes.len() as f64 / elapsed.as_secs_f64(),
        sizes
    );
}
