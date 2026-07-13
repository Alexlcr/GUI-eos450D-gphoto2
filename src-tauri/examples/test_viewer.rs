// Test du visualiseur sans interface: liste un dossier, extrait vignette et
// aperçu de chaque image, mesure les durées.
// Usage: cargo run --example test_viewer -- <dossier> [--raw <fichier>]
#[path = "../src/viewer.rs"]
mod viewer;

use std::time::Instant;

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let t0 = Instant::now();
    let images = viewer::list_images(&dir).expect("listage");
    println!("{} image(s) listée(s) en {:?}", images.len(), t0.elapsed());
    for img in &images {
        let t = Instant::now();
        let thumb = viewer::thumbnail_base64(&img.path);
        let tv = Instant::now();
        let prev = viewer::preview_base64(&img.path);
        match (&thumb, &prev) {
            (Ok(th), Ok(pv)) => println!(
                "  {} : vignette {} o en {:?}, aperçu {} o en {:?}",
                img.name,
                th.len() * 3 / 4,
                tv - t,
                pv.len() * 3 / 4,
                tv.elapsed()
            ),
            _ => println!("  {} : ERREUR {:?} / {:?}", img.name, thumb.err(), prev.err()),
        }
    }
    if let Some(raw) = std::env::args().nth(3) {
        let t = Instant::now();
        match viewer::raw_render_base64(&raw) {
            Ok(b) => println!("rendu RAW: {} o en {:?}", b.len() * 3 / 4, t.elapsed()),
            Err(e) => println!("rendu RAW ERREUR: {e}"),
        }
    }
}
