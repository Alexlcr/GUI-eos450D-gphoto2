# Changelog

## 0.3.0 — 2026-07-13

### Added

- **Image viewer tab**: browse a folder of CR2/JPEG images with a thumbnail
  filmstrip, click the main image to zoom to 100 %, and automatic display of
  every capture (manual, sequence, intervalometer) as it lands.
- **Two display modes**, switchable with a slide toggle:
  - *Embedded JPEG preview* (default): extracted from the CR2 without RAW
    decoding, reading only the needed byte ranges — browsing a folder of
    large RAW files stays instant (thumbnail ~1 ms, preview ~30 ms).
  - *RAW rendering*: real full-resolution development via
    imagepipe/rawloader (~3.5 s per 450D CR2), to judge focus at 100 % —
    the 450D's embedded preview tops out at 2256×1504.
- Previews are cached, so toggling JPEG ↔ RAW on an image already shown is
  instant; RAW decoding runs off the UI thread and independently of the
  camera thread, so the viewer stays usable during a running sequence.
- New app icon: 16×16 pixel-art camera (grayscale).

### Fixed

- **Viewer robustness pass** (post-feature audit):
  - Burst captures insert one filmstrip cell incrementally instead of
    rebuilding the whole strip — an intervalometer of N shots over a folder
    of M images no longer costs N×M thumbnail extractions.
  - Generation counters guard the strip refresh and thumbnail loading
    against reentrancy (no more orphan loops on detached cells or
    duplicated filmstrips).
  - Automatic display after a capture always uses the embedded preview,
    even when the RAW toggle is on — multi-second demosaics would pile up
    faster than captures arrive.
  - Native JPEG folders use the EXIF thumbnail (APP1/TIFF parser) instead
    of the full file — a folder of camera JPEGs used to send gigabytes of
    base64 to the webview.
  - CR2 preview selection is structural (IFD0 strip + JPEGInterchangeFormat
    tags) instead of a size cutoff that silently degraded >4 MB previews
    from newer bodies to the 160×120 thumbnail; a 64 MB allocation guard
    remains against corrupt files.
  - A failed display no longer leaves the previous image on screen under
    the new file's name (risk of judging sharpness on the wrong photo), and
    viewer errors no longer overwrite a running sequence's progress in the
    global status bar.
  - The very first capture into an empty viewer folder is now displayed in
    the main pane instead of only being highlighted in the filmstrip.
- **Wayland taskbar icon**: the `.desktop` entry and icon are installed
  under the Tauri identifier (`io.github.alexlcr.canonremote`); Wayland
  taskbars match window → icon through the `.desktop` file named after the
  app id, so the window icon now shows up (verified on KDE/Plasma).

### Packaging

- The package is now built with Tauri's production mode (`custom-protocol`
  feature, the mode `cargo tauri build` normally enables). Plain
  `cargo build --release` produces a dev-mode binary that embeds the
  absolute project path — hence the build machine's home directory — in the
  generated Tauri context.

## 0.2.0 — 2026-07-11

- **Reliable bulb mode**, validated on the camera: exposures run in a single
  internal session with a configurable duration timer, are cancellable
  mid-exposure (the shortened image is downloaded and kept), and the shutter
  close is retried on transient PTP errors so it is never left open.
- Ships a patched libgphoto2 `ptp2` driver (loaded via `CAMLIBS`) fixing an
  event-polling crash that made bulb unusable; patch and reproducible build
  script live in `packaging/`.
- Self-healing USB connection: if the camera enumerates but no longer
  answers, the connection is torn down and rebuilt automatically.
- Package built with neutralized paths (`--remap-path-prefix`) so panic
  messages don't leak the build machine's home directory.

## 0.1.0 — 2026-07-08

- Initial release: camera auto-detection, live view, ISO / shutter speed /
  aperture and advanced settings, manual capture with autofocus, named shot
  sequences, intervalometer, bulb with duration timer, persistent
  configuration, French / English / German / Russian interface.
