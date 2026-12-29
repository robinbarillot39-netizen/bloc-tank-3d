#!/usr/bin/env bash
# Installation clé en main de BLOC TANK 3D sur un serveur Linux (Ubuntu / Debian)
# Usage (sur votre serveur en SSH) :
#   curl -fsSL https://raw.githubusercontent.com/robinbarillot39-netizen/bloc-tank-3d/main/scripts/install-server.sh | sudo bash
# Avec un nom de domaine (HTTPS automatique via Caddy) :
#   curl -fsSL https://raw.githubusercontent.com/robinbarillot39-netizen/bloc-tank-3d/main/scripts/install-server.sh | sudo DOMAIN=monjeu.exemple.fr bash
set -euo pipefail

APP_DIR="/opt/bloc-tank-3d"
REPO_URL="https://github.com/robinbarillot39-netizen/bloc-tank-3d.git"
PORT="${PORT:-8080}"
DOMAIN="${DOMAIN:-}"

echo "=== [1/5] Dépendances système ==="
apt-get update -y
apt-get install -y git curl build-essential pkg-config

echo "=== [2/5] Installation de Rust (si absent) ==="
if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  export PATH="$HOME/.cargo/bin:$PATH"
fi
export PATH="/root/.cargo/bin:$HOME/.cargo/bin:$PATH"

echo "=== [3/5] Récupération du dépôt GitHub ==="
if [ -d "$APP_DIR/.git" ]; then
  git -C "$APP_DIR" pull --ff-only origin main
else
  git clone "$REPO_URL" "$APP_DIR"
fi

echo "=== [4/5] Compilation du serveur Rust (release) ==="
cargo build --release --manifest-path "$APP_DIR/server/Cargo.toml"

echo "=== [5/5] Service systemd 24/7 ==="
cat >/etc/systemd/system/bloc-tank.service <<EOF
[Unit]
Description=BLOC TANK 3D Rust HTTP/WebSocket Server
After=network.target

[Service]
Type=simple
WorkingDirectory=$APP_DIR
ExecStart=$APP_DIR/server/target/release/bloc-tank-server 0.0.0.0:$PORT $APP_DIR
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
systemctl enable --now bloc-tank.service

if command -v ufw >/dev/null 2>&1 && ufw status | grep -q "Status: active"; then
  ufw allow "$PORT/tcp" || true
  if [ -n "$DOMAIN" ]; then
    ufw allow 80/tcp || true
    ufw allow 443/tcp || true
  fi
fi

if [ -n "$DOMAIN" ]; then
  echo "=== Configuration HTTPS automatique avec Caddy pour $DOMAIN ==="
  apt-get install -y debian-keyring debian-archive-keyring apt-transport-https caddy || true
  cat >/etc/caddy/Caddyfile <<EOF
$DOMAIN {
    reverse_proxy 127.0.0.1:$PORT
}
EOF
  systemctl reload caddy || systemctl restart caddy || true
  echo ""
  echo "TERMINÉ ! Votre jeu est en ligne sur : https://$DOMAIN/voxel-tank.html"
else
  PUB_IP="$(curl -fsS https://ifconfig.me 2>/dev/null || hostname -I | awk '{print $1}')"
  echo ""
  echo "TERMINÉ ! Votre jeu est en ligne sur : http://$PUB_IP:$PORT/voxel-tank.html"
fi
