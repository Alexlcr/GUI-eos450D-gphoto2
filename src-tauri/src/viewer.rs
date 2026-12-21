// Visualiseur d'images: extraction d'aperçus JPEG et rendu RAW.
//
// Un CR2 est un TIFF little-endian dont les premiers IFD contiennent des
// aperçus JPEG prêts à l'emploi, générés par le boîtier (vérifié sur les
// fichiers du 450D):
//   IFD0: aperçu 2256×1504 (tags StripOffsets/StripByteCounts) — l'affichage
//   IFD1: vignette 160×120 (tags JPEGInterchangeFormat/…Length) — la pellicule
//   IFD2+: données capteur (dont un blob compressé en JPEG *lossless*,
//          inaffichable par un navigateur — ne jamais les servir).
// On ne lit que les plages d'octets utiles, jamais le fichier entier: le
// balayage d'un dossier de gros RAW reste fluide.
//
// Le mode « Rendu RAW » développe réellement le fichier (dématriçage, balance
// des blancs…) via LibRaw — plus lent, mais pleine résolution:
// c'est le mode à utiliser pour juger la mise au point à 100 %.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Extensions ouvertes par le visualiseur (comparaison insensible à la casse).
const RAW_EXTS: [&str; 1] = ["cr2"];
const JPEG_EXTS: [&str; 2] = ["jpg", "jpeg"];

#[derive(Serialize, Clone, Debug)]
pub struct ImageEntry {
    pub name: String,
    pub path: String,
    pub modified_ms: u64,
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_raw(path: &Path) -> bool {
    RAW_EXTS.contains(&ext_lower(path).as_str())
}

fn is_viewable(path: &Path) -> bool {
    let ext = ext_lower(path);
    RAW_EXTS.contains(&ext.as_str()) || JPEG_EXTS.contains(&ext.as_str())
}

/// Liste les images d'un dossier, les plus récentes d'abord (l'usage premier
/// est « voir ce que je viens de capturer »).
pub fn list_images(dir: &str) -> Result<Vec<ImageEntry>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("Dossier illisible: {e}"))?;
    let mut images: Vec<ImageEntry> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() || !is_viewable(&path) {
                return None;
            }
            let modified_ms = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Some(ImageEntry {
                name: path.file_name()?.to_string_lossy().to_string(),
                path: path.to_string_lossy().to_string(),
                modified_ms,
            })
        })
        .collect();
    images.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then(a.name.cmp(&b.name)));
    Ok(images)
}

/// Aperçu d'affichage, en JPEG encodé base64.
pub fn preview_base64(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    if !is_viewable(p) {
        return Err("Format non pris en charge".to_string());
    }
    let jpeg = if is_raw(p) {
        extract_jpeg_blob(p, BlobKind::Preview)?
    } else {
        std::fs::read(p).map_err(|e| format!("Fichier illisible: {e}"))?
    };
    Ok(STANDARD.encode(jpeg))
}

/// Vignette pour la pellicule, en JPEG encodé base64.
pub fn thumbnail_base64(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    if !is_viewable(p) {
        return Err("Format non pris en charge".to_string());
    }
    let jpeg = if is_raw(p) {
        // La vignette dédiée peut manquer selon le modèle: retomber sur
        // l'aperçu (plus lourd mais toujours présent).
        extract_jpeg_blob(p, BlobKind::Thumbnail)
            .or_else(|_| extract_jpeg_blob(p, BlobKind::Preview))?
    } else {
        // JPEG natif: la vignette EXIF (~2 Ko) plutôt que le fichier entier
        // — un dossier de JPEG boîtier (3-10 Mo pièce) transformerait sinon
        // la pellicule en gigaoctets de base64 côté interface.
        match exif_thumbnail(p) {
            Ok(thumb) => thumb,
            Err(_) => {
                const MAX_INLINE_JPEG: u64 = 2 * 1024 * 1024;
                let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(u64::MAX);
                if size > MAX_INLINE_JPEG {
                    return Err(
                        "JPEG sans vignette EXIF, trop lourd pour la pellicule".to_string()
                    );
                }
                std::fs::read(p).map_err(|e| format!("Fichier illisible: {e}"))?
            }
        }
    };
    Ok(STANDARD.encode(jpeg))
}

/// Extrait la vignette EXIF d'un fichier JPEG: segment APP1 « Exif », qui
/// contient un mini-TIFF little-endian dont l'IFD1 pointe la vignette via
/// les tags JPEGInterchangeFormat. Les offsets y sont relatifs au début du
/// mini-TIFF. (Les EXIF big-endian, rares côté Canon, sont refusés et
/// retombent sur le comportement de secours de l'appelant.)
fn exif_thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("Fichier illisible: {e}"))?;
    // L'APP1 est plafonné à 64 Kio par le format et arrive en tête de fichier.
    let mut head = vec![0u8; 128 * 1024];
    let n = file
        .read(&mut head)
        .map_err(|e| format!("Lecture impossible: {e}"))?;
    head.truncate(n);
    if head.len() < 4 || head[0..2] != [0xFF, 0xD8] {
        return Err("Pas un JPEG".to_string());
    }
    // Balaye les segments jusqu'à APP1/Exif.
    let mut pos = 2usize;
    let tiff_start = loop {
        if pos + 4 > head.len() || head[pos] != 0xFF {
            return Err("Segment APP1 Exif introuvable".to_string());
        }
        let marker = head[pos + 1];
        let seg_len = u16::from_be_bytes([head[pos + 2], head[pos + 3]]) as usize;
        if marker == 0xE1 && head.get(pos + 4..pos + 10) == Some(b"Exif\x00\x00") {
            break pos + 10;
        }
        // SOS (début des données image): plus aucun APP1 possible après.
        if marker == 0xDA {
            return Err("Segment APP1 Exif introuvable".to_string());
        }
        pos += 2 + seg_len;
    };
    let tiff = head
        .get(tiff_start..)
        .ok_or("APP1 tronqué")?;
    if tiff.len() < 8 || &tiff[0..4] != b"II\x2a\x00" {
        return Err("EXIF non little-endian".to_string());
    }
    let u16le = |o: usize| tiff.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32le = |o: usize| {
        tiff.get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mut ifd_off = u32le(4).ok_or("EXIF tronqué")? as usize;
    for _ in 0..2 {
        // IFD0 (métadonnées) puis IFD1 (vignette)
        if ifd_off == 0 {
            break;
        }
        let count = u16le(ifd_off).ok_or("EXIF tronqué")? as usize;
        let (mut off, mut len) = (None, None);
        for i in 0..count {
            let e = ifd_off + 2 + i * 12;
            let (Some(tag), Some(val)) = (u16le(e), u32le(e + 8)) else {
                break;
            };
            match tag {
                TAG_JPEG_OFFSET => off = Some(val as usize),
                TAG_JPEG_BYTES => len = Some(val as usize),
                _ => {}
            }
        }
        if let (Some(o), Some(l)) = (off, len) {
            let blob = tiff
                .get(o..o.saturating_add(l))
                .ok_or("Vignette EXIF hors du segment")?;
            if blob.starts_with(&[0xFF, 0xD8]) {
                return Ok(blob.to_vec());
            }
        }
        ifd_off = u32le(ifd_off + 2 + count * 12).ok_or("EXIF tronqué")? as usize;
    }
    Err("Pas de vignette EXIF".to_string())
}

/// Rendu RAW réel via LibRaw (dématriçage complet), en JPEG encodé base64. Lent
/// (plusieurs secondes): à appeler hors du thread de l'interface.
pub fn raw_render_base64(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    if !is_raw(p) {
        // Pour un JPEG, le « rendu RAW » n'a pas de sens: servir le fichier.
        return preview_base64(path);
    }
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::os::raw::{c_char, c_int, c_void};

    #[repr(C)]
    struct RawImage {
        data: *const u8,
        length: usize,
        width: u32,
        height: u32,
        owner: *mut c_void,
    }
    extern "C" {
        fn canon_raw_render(path: *const c_char, out: *mut RawImage,
            error: *mut c_char, error_len: usize) -> c_int;
        fn canon_raw_free(image: *mut RawImage);
    }
    struct OwnedImage(RawImage);
    impl Drop for OwnedImage {
        fn drop(&mut self) { unsafe { canon_raw_free(&mut self.0) } }
    }
    let path = CString::new(p.as_os_str().as_bytes()).map_err(|_| "Chemin invalide")?;
    let mut image = OwnedImage(RawImage {
        data: std::ptr::null(), length: 0, width: 0, height: 0, owner: std::ptr::null_mut()
    });
    let mut error = [0 as c_char; 256];
    let result = unsafe { canon_raw_render(path.as_ptr(), &mut image.0, error.as_mut_ptr(), error.len()) };
    if result != 0 {
        let message = unsafe { CStr::from_ptr(error.as_ptr()) }.to_string_lossy();
        return Err(format!("Décodage RAW impossible (LibRaw): {message}"));
    }
    let width = u16::try_from(image.0.width).map_err(|_| "Image trop large")?;
    let height = u16::try_from(image.0.height).map_err(|_| "Image trop haute")?;
    if image.0.data.is_null() || image.0.length == 0 {
        return Err("Image RAW vide".into());
    }
    let pixels = unsafe { std::slice::from_raw_parts(image.0.data, image.0.length) };
    let mut jpeg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpeg, 90)
        .encode(pixels, width, height, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("Encodage JPEG impossible: {e}"))?;
    Ok(STANDARD.encode(jpeg))
}

enum BlobKind {
    Preview,
    Thumbnail,
}

/// Tags TIFF utilisés.
const TAG_COMPRESSION: u16 = 0x0103;
const TAG_STRIP_OFFSET: u16 = 0x0111;
const TAG_STRIP_BYTES: u16 = 0x0117;
const TAG_JPEG_OFFSET: u16 = 0x0201;
const TAG_JPEG_BYTES: u16 = 0x0202;
const COMPRESSION_JPEG: u32 = 6;

/// Extrait un blob JPEG embarqué d'un CR2 en ne lisant que l'en-tête TIFF
/// puis la plage d'octets du blob.
fn extract_jpeg_blob(path: &Path, kind: BlobKind) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("Fichier illisible: {e}"))?;
    // Les IFD d'aperçu tiennent largement dans les premiers 64 Kio.
    let mut head = vec![0u8; 64 * 1024];
    let n = file
        .read(&mut head)
        .map_err(|e| format!("Lecture impossible: {e}"))?;
    head.truncate(n);

    if head.len() < 8 || &head[0..4] != b"II\x2a\x00" {
        return Err("Pas un CR2/TIFF little-endian".to_string());
    }
    let u16le = |o: usize| -> Option<u16> {
        head.get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32le = |o: usize| -> Option<u32> {
        head.get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };

    // Parcourt la chaîne d'IFD et collecte les blobs JPEG candidats. La
    // sélection est STRUCTURELLE, pas par taille: dans un CR2, le strip
    // JPEG d'IFD0 est toujours l'aperçu, et les tags JPEGInterchangeFormat
    // (n'importe quel IFD précoce) désignent des vignettes — tandis que le
    // strip des IFD suivants est le capteur en JPEG lossless (Compression=6
    // lui aussi!), inaffichable: ne jamais le retenir.
    let mut candidates: Vec<(u32, u32)> = Vec::new();
    let mut ifd_off = u32le(4).ok_or("En-tête tronqué")? as usize;
    for ifd_index in 0..4 {
        if ifd_off == 0 {
            break;
        }
        let count = match u16le(ifd_off) {
            Some(c) => c as usize,
            // IFD au-delà de l'en-tête lu: les suivants concernent les
            // données capteur, on peut s'arrêter.
            None => break,
        };
        let (mut strip_off, mut strip_len, mut jpeg_off, mut jpeg_len, mut compression) =
            (None, None, None, None, None);
        for i in 0..count {
            let e = ifd_off + 2 + i * 12;
            let (Some(tag), Some(val)) = (u16le(e), u32le(e + 8)) else {
                break;
            };
            match tag {
                TAG_COMPRESSION => compression = Some(val),
                TAG_STRIP_OFFSET => strip_off = Some(val),
                TAG_STRIP_BYTES => strip_len = Some(val),
                TAG_JPEG_OFFSET => jpeg_off = Some(val),
                TAG_JPEG_BYTES => jpeg_len = Some(val),
                _ => {}
            }
        }
        if let (Some(o), Some(l)) = (jpeg_off, jpeg_len) {
            candidates.push((o, l));
        }
        // Strip retenu uniquement sur IFD0 (l'aperçu, par construction du
        // format) et si Compression=6.
        if ifd_index == 0 && compression == Some(COMPRESSION_JPEG) {
            if let (Some(o), Some(l)) = (strip_off, strip_len) {
                candidates.push((o, l));
            }
        }
        ifd_off = match u32le(ifd_off + 2 + count * 12) {
            Some(next) => next as usize,
            None => break,
        };
    }

    // Garde-fou d'allocation face à un fichier corrompu (une longueur
    // aberrante ne doit pas allouer des gigaoctets).
    const MAX_BLOB_BYTES: u32 = 64 * 1024 * 1024;
    candidates.retain(|&(_, l)| l > 0 && l <= MAX_BLOB_BYTES);
    if candidates.is_empty() {
        return Err("Aucun aperçu JPEG embarqué trouvé".to_string());
    }
    let &(off, len) = match kind {
        BlobKind::Preview => candidates.iter().max_by_key(|&&(_, l)| l),
        BlobKind::Thumbnail => candidates.iter().min_by_key(|&&(_, l)| l),
    }
    .expect("candidates non vide");

    let mut jpeg = vec![0u8; len as usize];
    file.seek(SeekFrom::Start(off as u64))
        .map_err(|e| format!("Lecture impossible: {e}"))?;
    file.read_exact(&mut jpeg)
        .map_err(|e| format!("Aperçu tronqué: {e}"))?;
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return Err("Aperçu embarqué invalide (pas un JPEG)".to_string());
    }
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_raw_reports_decoder_error() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/nonexistent-test-image.cr2");
        let result = raw_render_base64(path.to_str().unwrap());
        assert!(result.unwrap_err().contains("LibRaw"));
    }

    #[test]
    fn file_extensions_are_case_insensitive() {
        assert!(is_raw(Path::new("sample.CR2")));
        assert!(is_viewable(Path::new("sample.JPEG")));
        assert!(!is_viewable(Path::new("sample.txt")));
    }
}
