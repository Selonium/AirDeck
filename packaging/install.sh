#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

echo "Installing AirDeck binaries and systemd split-tunnel helper..."
sudo install -Dm755 target/release/airdeck /usr/local/bin/airdeck
sudo install -Dm755 target/release/airdeck-helper /usr/local/bin/airdeck-helper
sudo install -Dm644 packaging/airdeck-helper.service /etc/systemd/system/airdeck-helper.service
sudo install -Dm644 packaging/airdeck.desktop /usr/local/share/applications/airdeck.desktop

if [ -d /etc/NetworkManager/conf.d ]; then
    sudo install -Dm644 packaging/99-airdeck-unmanaged.conf /etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf
    sudo systemctl reload NetworkManager 2>/dev/null || true
fi

sudo systemctl daemon-reload
sudo systemctl enable --now airdeck-helper.service

echo "AirDeck installed! Launch from your KDE menu or run 'airdeck'."
