// Test manuel du backend caméra sans passer par l'interface Tauri complète,
// pour vérifier la connexion réelle au Canon EOS 450D.
#[path = "../src/camera.rs"]
mod camera;

#[tokio::main]
async fn main() {
    let handle = camera::CameraHandle::new();
    match handle.connect().await {
        Ok(info) => {
            println!("Connecté: {} ({})", info.model, info.port);
            match handle.get_config_choices().await {
                Ok(choices) => println!("Réglages disponibles: {:#?}", choices),
                Err(e) => println!("Erreur lecture réglages: {e}"),
            }
        }
        Err(e) => println!("Erreur connexion: {e}"),
    }
}
