#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -f "$SCRIPT_DIR/airdeck" ] && [ -f "$SCRIPT_DIR/airdeck-helper" ]; then
    BIN_DIR="$SCRIPT_DIR"
    PKG_DIR="$SCRIPT_DIR"
else
    BIN_DIR="$SCRIPT_DIR/../target/release"
    PKG_DIR="$SCRIPT_DIR"
fi

echo "Installing AirDeck binaries and systemd split-tunnel helper..."
sudo install -Dm755 "$BIN_DIR/airdeck" /usr/local/bin/airdeck
sudo install -Dm755 "$BIN_DIR/airdeck-helper" /usr/local/bin/airdeck-helper
sudo install -Dm644 "$PKG_DIR/airdeck-helper.service" /etc/systemd/system/airdeck-helper.service
sudo install -Dm644 "$PKG_DIR/airdeck.desktop" /usr/local/share/applications/airdeck.desktop

if [ -d /etc/NetworkManager/conf.d ]; then
    sudo install -Dm644 "$PKG_DIR/99-airdeck-unmanaged.conf" /etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf
    sudo systemctl reload NetworkManager 2>/dev/null || true
fi

sudo systemctl daemon-reload
sudo systemctl enable --now airdeck-helper.service

echo "AirDeck installed! Launch from your KDE menu or run 'airdeck'."
