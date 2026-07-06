# Canon EOS Remote (gphoto2 GUI)

A graphical interface to remote-control a Canon EOS 450D (and probably other
gphoto2-compatible EOS bodies) from Linux, similar in spirit to Canon's EOS
Utility (Windows), built on top of [gphoto2](http://gphoto.org/) and
[libgphoto2](https://github.com/gphoto/libgphoto2).

**Context**: this is a "vibe coded" project for a very niche need (tethering
an old Canon 450D on Linux, with no simple EOS Utility equivalent). It was
built with [Claude Code](https://claude.com/claude-code) (AI assistance),
with a real human driving the actual hardware testing, architecture
decisions, and code review — no pretense of polished, professional software.
If you land here searching for a solution to a similar problem, great: that
is exactly why this is public.

The interface is available in **French, English, German, and Russian**
(switchable from a language selector in the top bar of the app).

## Features

- Automatic camera connection / detection
- Live view
- ISO / shutter speed / aperture settings, plus an advanced settings section
  (white balance, exposure compensation, picture style, metering mode, drive
  mode, color space — whatever the connected body actually exposes)
- Manual capture with autofocus triggering
- Custom shot sequences (different settings per shot), with the ability to
  save/reload named sequences
- Intervalometer / timelapse (shot count or total duration), resilient to a
  single failed capture (logs the error and keeps going instead of aborting
  the whole run)
- Bulb exposure support with a configurable duration timer (**experimental**
  — see Known limitations below)
- Persistent configuration (save folders, saved sequences)

## Tech stack

- Backend: Rust + [Tauri 2](https://tauri.app/) + the
  [`gphoto2`](https://crates.io/crates/gphoto2) crate (real `libgphoto2`
  bindings, no shelling out to the `gphoto2` CLI)
  - A dedicated thread owns the camera object and serializes all access
    (gphoto2 is not thread-safe)
- Frontend: static HTML/CSS/JS, no framework, no build step (no Node.js/npm
  required)

## Building / installing

### System dependencies (Arch Linux)

```
pacman -S rust webkit2gtk-4.1 gtk3 libgphoto2
```

### Running in development

```
cargo install tauri-cli --locked   # once
cd src-tauri
cargo tauri dev
```

### Installable Arch package

#### Option A: build it yourself

A `PKGBUILD` is provided at the repository root:

```
makepkg -f
sudo pacman -U canon-remote-*.pkg.tar.zst
```

(`--nodeps` may be needed if Rust comes from `rustup` rather than pacman's
`rust` package.)

#### Option B: use the pre-built package

A ready-to-install package is available in [`release/`](release/):

```
sudo pacman -U release/canon-remote-0.1.0-1-x86_64.pkg.tar.zst
```

Verify its integrity before installing:

```
sha256sum release/canon-remote-0.1.0-1-x86_64.pkg.tar.zst
```

Expected checksum:

```
1421e4213c973c15f62823ea9bf3946146c2aca2a7124d9e9175444001d2499c
```

## Known limitations

- Only tested on a Canon EOS 450D. Other EOS bodies should work (same
  gphoto2/PTP mechanism) but the exact names of advanced settings may vary
  by model/firmware.
- Live view autofocus on the 450D is limited by the hardware itself (first
  Canon body with live view, very slow contrast-detect AF) — independent of
  this software.
- The camera needs a memory card inserted to be able to release the
  shutter at all, even in "Internal RAM" capture-target mode (a Canon
  firmware limitation, not a software one).
- **Bulb mode is experimental and not fully reliable yet.** It doesn't use
  gphoto2's event system (`wait_event` caused native crashes with this
  body/libgphoto2 version during testing); instead it detects the
  resulting file by diffing directory listings before/after the exposure.
  This has proven fragile in practice — long-exposure noise reduction
  timing, Canon's folder rollover at 9999 shots, and how "Internal RAM"
  vs "Memory card" capture targets are actually written to storage add up
  to several edge cases that aren't fully solved. Treat bulb captures as
  best-effort for now; contributions welcome if you have a cleaner
  approach for this camera generation.

## License

[MIT](LICENSE) — do whatever you want with it; if it saves you an evening
of fighting with camera tethering on Linux, it did its job.
