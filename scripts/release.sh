#!/bin/bash
# Sortie d'une version : scripts/release.sh 1.0.13 "Notes de version"
# Construit et joint le zip Mac ici ; GitHub ajoute ensuite Windows et Linux (workflow Release).
set -euo pipefail
cd "$(dirname "$0")/.."
V="${1:?version x.y.z}"; NOTES="${2:-MéloDyx pour Mac, Windows et Linux.}"
[[ "$V" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Version invalide : $V"; exit 1; }
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$PATH"
sed -i '' -E "s/^version = \"[0-9.]+\"/version = \"$V\"/" Cargo.toml
cargo test --quiet
packaging/macos.sh
git add -A
git commit -q -m "Version $V" || true
git push -q origin HEAD
git tag "v$V"
git push -q origin "v$V"
gh release create "v$V" dist/MeloDyx-Mac.zip --title "MéloDyx Desktop $V" --notes "$NOTES" 2>/dev/null \
  || gh release upload "v$V" dist/MeloDyx-Mac.zip --clobber
echo "Release v$V publiée (Mac joint ; Windows et Linux suivent sur GitHub)."
