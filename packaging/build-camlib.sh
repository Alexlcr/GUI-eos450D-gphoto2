#!/usr/bin/env bash
# Reconstruit le pilote libgphoto2 ptp2 patché (src-tauri/camlibs/ptp2.so)
# depuis les sources officielles + le correctif local. À relancer quand la
# version de libgphoto2 du système change (le camlib doit correspondre à
# l'ABI de la libgphoto2 installée).
#
# Usage: packaging/build-camlib.sh [version]   (défaut: version installée)
# Dépendances: base-devel (gcc, make), curl, libgphoto2 (headers).
set -euo pipefail

cd "$(dirname "$0")/.."
REPO_ROOT=$PWD

VERSION="${1:-$(pacman -Q libgphoto2 2>/dev/null | awk '{print $2}' | cut -d- -f1)}"
if [ -z "$VERSION" ]; then
    echo "Version de libgphoto2 introuvable — passez-la en argument." >&2
    exit 1
fi
PATCH="$REPO_ROOT/packaging/libgphoto2-2.5.34-duplicate-dpd-memset.patch"

WORKDIR=$(mktemp -d)
trap 'rm -rf "$WORKDIR"' EXIT
cd "$WORKDIR"

echo "== Téléchargement libgphoto2 $VERSION"
curl -sSfL -o src.tar.xz \
    "https://github.com/gphoto/libgphoto2/releases/download/v$VERSION/libgphoto2-$VERSION.tar.xz"
tar xf src.tar.xz
cd "libgphoto2-$VERSION"

echo "== Application du correctif (duplicate_DevicePropDesc memset)"
# -p1 relatif à la racine du dépôt libgphoto2 upstream; le patch du dépôt a
# été généré avec des chemins libgphoto2-2.5.34/..., d'où le -p1.
patch -p1 < "$PATCH"

echo "== Compilation (camlib ptp2 uniquement)"
./configure --with-camlibs=ptp2 --disable-nls --prefix=/tmp/unused > /dev/null
make -j"$(nproc)" > /dev/null

echo "== Installation dans src-tauri/camlibs/"
strip camlibs/.libs/ptp2.so
install -Dm755 camlibs/.libs/ptp2.so "$REPO_ROOT/src-tauri/camlibs/ptp2.so"

# Neutralise le RUNPATH inséré par libtool: il pointe vers les répertoires
# de build temporaires (inutile à l'exécution, et il divulguerait le chemin
# de build — donc potentiellement le nom d'utilisateur — dans le binaire
# publié). Mise à zéro de la chaîne dans .dynstr: l'ELF reste valide.
python3 - "$REPO_ROOT/src-tauri/camlibs/ptp2.so" <<'PYEOF'
import sys
p = sys.argv[1]
data = bytearray(open(p, 'rb').read())
for needle in (b'/.libs', b'/tmp/'):
    i = data.find(needle)
    while i != -1:
        start = i
        while start > 0 and data[start - 1] != 0:
            start -= 1
        end = data.index(b'\x00', i)
        for k in range(start, end):
            data[k] = 0
        i = data.find(needle, end)
open(p, 'wb').write(data)
PYEOF

echo "OK: $REPO_ROOT/src-tauri/camlibs/ptp2.so (libgphoto2 $VERSION)"
