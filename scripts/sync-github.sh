#!/usr/bin/env bash
# Synchronise et pousse automatiquement les modifications vers GitHub (origin/main).
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_DIR"

MSG="${1:-Mise à jour BLOC TANK 3D ($(date '+%Y-%m-%d %H:%M'))}"

# Si lancé depuis l'environnement Antigravity, synchronise d'abord le fichier principal et le serveur Rust
ARTIFACT_HTML="/home/antigravity/.gemini/jetski/brain/v1/default/jetski_remote_agents_3p_devbox/f98454fd-7484-4e00-8759-f306e4a6654a/voxel-tank.html"
RUST_SRC="/home/antigravity/bloc-tank-rust"
if [ -f "$ARTIFACT_HTML" ]; then
  cp "$ARTIFACT_HTML" "$REPO_DIR/voxel-tank.html"
fi
if [ -f "$RUST_SRC/server/src/main.rs" ]; then
  cp "$RUST_SRC/server/src/main.rs" "$REPO_DIR/server/src/main.rs"
  cp "$RUST_SRC/server/Cargo.toml" "$REPO_DIR/server/Cargo.toml"
fi
if [ -f "$RUST_SRC/engine-wasm/src/lib.rs" ]; then
  cp "$RUST_SRC/engine-wasm/src/lib.rs" "$REPO_DIR/engine-wasm/src/lib.rs"
fi

git add -A
if git diff --cached --quiet; then
  echo "Aucune modification à publier."
  exit 0
fi

git commit -m "$MSG"
git push origin main
echo "Synchronisé sur GitHub : $MSG"
