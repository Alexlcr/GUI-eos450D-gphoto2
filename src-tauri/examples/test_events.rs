// Diagnostic bas niveau: exécute la séquence bulb en session interne et
// affiche chaque événement PTP reçu, pour voir si FILE_ADDED parvient à la
// crate. Usage: cargo run --example test_events -- [secondes]
#[path = "../src/camera.rs"]
mod camera;

use gphoto2::widget::{RadioWidget, ToggleWidget};
use gphoto2::Context;
use std::time::{Duration, Instant};

fn main() {
    // RUST_LOG=debug (ou trace) fait remonter les logs internes de
    // libgphoto2 — indispensable pour voir si bulbstart part réellement.
    env_logger::init();
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);

    // Même résolution du pilote patché que l'application.
    if std::env::var_os("CAMLIBS").is_none() {
        if let Some(dir) = camera::patched_camlibs_dir() {
            std::env::set_var("CAMLIBS", &dir);
            println!("CAMLIBS = {dir}");
        }
    }

    let context = Context::new().expect("contexte");
    let camera = context.autodetect_camera().wait().expect("connexion");
    println!("Connecté: {}", camera.abilities().model());

    let ct = camera
        .config_key::<RadioWidget>("capturetarget")
        .wait()
        .expect("capturetarget");
    println!("capturetarget actuel: {}", ct.choice());
    ct.set_choice("Internal RAM").expect("choix RAM");
    camera.set_config(&ct).wait().expect("set RAM");
    println!("capturetarget → Internal RAM");

    let bulb = camera.config_key::<ToggleWidget>("bulb").wait().expect("bulb");
    bulb.set_toggled(true);
    camera.set_config(&bulb).wait().expect("bulb=1");
    println!("obturateur OUVERT, pose {secs}s…");

    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        match camera.wait_event(Duration::from_millis(500)).wait() {
            Ok(ev) => println!("  [pose] {ev:?}"),
            Err(e) => println!("  [pose] ERR {e}"),
        }
    }

    let bulb = camera.config_key::<ToggleWidget>("bulb").wait().expect("bulb");
    bulb.set_toggled(false);
    camera.set_config(&bulb).wait().expect("bulb=0");
    println!("obturateur FERMÉ, drainage 45s…");

    let deadline = Instant::now() + Duration::from_secs(45);
    while Instant::now() < deadline {
        match camera.wait_event(Duration::from_secs(2)).wait() {
            Ok(gphoto2::camera::CameraEvent::NewFile(p)) => {
                println!("  FILE_ADDED: {}/{}", p.folder(), p.name());
                return;
            }
            Ok(gphoto2::camera::CameraEvent::Timeout) => {}
            Ok(ev) => println!("  [drain] {ev:?}"),
            Err(e) => println!("  [drain] ERR {e}"),
        }
    }
    println!("AUCUN FILE_ADDED reçu");
}
