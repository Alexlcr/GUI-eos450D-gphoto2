// Vérifie la réinitialisation USB automatique du boîtier (usb_reset_canon).
#[path = "../src/camera.rs"]
mod camera;

fn main() {
    println!("usb_reset_canon() = {}", camera::usb_reset_canon());
}
