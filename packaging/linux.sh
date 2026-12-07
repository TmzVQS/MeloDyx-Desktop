#!/usr/bin/env bash
# Construit dist/MeloDyx-x86_64.AppImage (sur Linux x86_64 ; c'est ce que fait l'action GitHub « Ordinateur »).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
rm -rf dist AppDir && mkdir -p dist AppDir/usr/bin AppDir/usr/share/icons/hicolor/256x256/apps
cp target/release/melodyx AppDir/usr/bin/melodyx
cp assets/icon-256.png AppDir/melodyx.png
cp assets/icon-256.png AppDir/usr/share/icons/hicolor/256x256/apps/melodyx.png
cat > AppDir/melodyx.desktop <<DESK
[Desktop Entry]
Type=Application
Name=MéloDyx
Comment=YouTube Music sans pub, hors ligne, synchronisé avec ton téléphone
Exec=melodyx
Icon=melodyx
Categories=AudioVideo;Audio;Player;
StartupWMClass=melodyx
DESK
printf '#!/bin/sh\nHERE="$(dirname "$(readlink -f "$0")")"\nexec "$HERE/usr/bin/melodyx" "$@"\n' > AppDir/AppRun
chmod +x AppDir/AppRun AppDir/usr/bin/melodyx
curl -fsSL -o appimagetool https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
chmod +x appimagetool
ARCH=x86_64 ./appimagetool --appimage-extract-and-run AppDir dist/MeloDyx-x86_64.AppImage
rm -rf AppDir appimagetool
