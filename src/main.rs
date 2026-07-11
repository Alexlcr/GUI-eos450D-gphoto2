use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let t0 = Instant::now();
    let mut pipeline = imagepipe::Pipeline::new_from_file(&path).expect("décodage");
    let img = pipeline.output_8bit(None).expect("pipeline");
    let t1 = Instant::now();
    let enc = jpeg_encoder::Encoder::new_file("/tmp/rendu_raw.jpg", 90).expect("fichier");
    enc.encode(&img.data, img.width as u16, img.height as u16, jpeg_encoder::ColorType::Rgb)
        .expect("encodage");
    println!(
        "{}x{} | décodage+pipeline: {:?} | encodage: {:?}",
        img.width, img.height, t1 - t0, t1.elapsed()
    );
}
