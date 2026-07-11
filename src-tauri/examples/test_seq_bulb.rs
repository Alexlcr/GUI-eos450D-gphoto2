// Reproduit le scénario « séquence avec bulb »: pose bulb, puis capture
// normale immédiate (comme un plan 2 après un plan 1 en bulb), puis un
// second bulb. Vérifie que le boîtier reste pilotable entre les prises.
// Usage: cargo run --example test_seq_bulb -- <dossier> [vitesse_normale]
#[path = "../src/camera.rs"]
mod camera;

#[tokio::main]
async fn main() {
    let save_dir = std::env::args().nth(1).unwrap_or_else(|| "/tmp".to_string());
    let normal_speed = std::env::args().nth(2).unwrap_or_else(|| "1/60".to_string());

    let handle = camera::CameraHandle::new();
    match handle.connect().await {
        Ok(info) => println!("Connecté: {} ({})", info.model, info.port),
        Err(e) => {
            println!("Erreur connexion: {e}");
            return;
        }
    }

    println!("1) Pose bulb 4s…");
    match handle.capture_single(save_dir.clone(), Some(4)).await {
        Ok(p) => println!("   OK: {p}"),
        Err(e) => {
            println!("   ERREUR: {e}");
            return;
        }
    }

    println!("2) Vitesse {normal_speed} puis capture normale immédiate…");
    if let Err(e) = handle
        .set_config("shutterspeed".into(), normal_speed)
        .await
    {
        println!("   ERREUR réglage vitesse: {e}");
        return;
    }
    match handle.capture_single(save_dir.clone(), None).await {
        Ok(p) => println!("   OK: {p}"),
        Err(e) => {
            println!("   ERREUR: {e}");
            return;
        }
    }

    println!("3) Retour en bulb puis seconde pose 4s…");
    if let Err(e) = handle.set_config("shutterspeed".into(), "bulb".into()).await {
        println!("   ERREUR réglage vitesse: {e}");
        return;
    }
    match handle.capture_single(save_dir, Some(4)).await {
        Ok(p) => println!("   OK: {p}"),
        Err(e) => println!("   ERREUR: {e}"),
    }
}
