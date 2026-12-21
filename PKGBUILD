pkgname=canon-remote
pkgver=0.3.0
pkgrel=1
pkgdesc="Interface graphique pour piloter un Canon EOS via gphoto2 (live view, séquences, intervallomètre)"
arch=('x86_64')
license=('MIT')
depends=('webkit2gtk-4.1' 'gtk3' 'libgphoto2' 'libraw')
makedepends=('rust' 'cargo' 'pkgconf' 'gcc')
optdepends=('gphoto2: outils en ligne de commande gphoto2 pour le diagnostic')
source=()
sha256sums=()

build() {
  cd "$startdir/src-tauri"
  # Réécrit les chemins de compilation embarqués dans le binaire (messages de
  # panique, infos de débogage) pour ne pas divulguer le répertoire personnel
  # ni le nom d'utilisateur de la machine de build.
  export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$startdir=/build"
  # custom-protocol = mode production de Tauri: sans elle le contexte généré
  # (cfg dev) embarque le chemin absolu du projet dans le binaire.
  cargo build --release --locked --features custom-protocol
}

package() {
  install -Dm755 "$startdir/src-tauri/target/release/canon-remote" "$pkgdir/usr/bin/canon-remote"
  # Pilote libgphoto2 ptp2 patché, chargé via CAMLIBS par l'application
  # (correctif du plantage d'événements indispensable au mode bulb, cf.
  # packaging/ et la section « Bulb mode notes » du README).
  install -Dm755 "$startdir/src-tauri/camlibs/ptp2.so" "$pkgdir/usr/lib/canon-remote/camlibs/ptp2.so"
  # Nom canonique Freedesktop = identifiant Tauri (io.github.alexlcr.canonremote):
  # sous Wayland (KDE/GNOME), la barre des tâches associe la fenêtre à son
  # icône en cherchant le fichier .desktop portant le nom de l'app_id.
  install -Dm644 "$startdir/packaging/io.github.alexlcr.canonremote.desktop" "$pkgdir/usr/share/applications/io.github.alexlcr.canonremote.desktop"
  install -Dm644 "$startdir/src-tauri/icons/icon.png" "$pkgdir/usr/share/icons/hicolor/256x256/apps/io.github.alexlcr.canonremote.png"
  install -Dm644 "$startdir/LICENSE" "$pkgdir/usr/share/licenses/canon-remote/LICENSE"
}
