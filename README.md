# AirDeck

[![CI](https://img.shields.io/github/actions/workflow/status/Selonium/AirDeck/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Selonium/AirDeck/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Selonium/AirDeck?style=flat-square)](https://github.com/Selonium/AirDeck/releases)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](Cargo.toml)

A Linux tray client for AirVPN written in Rust with Qt 6 and Kirigami 6. It talks to AirVPN's `bluetit` daemon for VPN connections and uses `cgroup v2` plus `nftables` for per-app split tunneling. On KDE Plasma it follows the system style and color scheme, with a Qt Fusion fallback on other desktops.

## Features

- tray popover that opens on left-click, with right-click quick connect to your last country and a country picker; runs as a single background instance
- searchable list of AirVPN countries and servers, cached locally and sortable by ping, load, or name
- automatic server selection picking the lowest-load server in your chosen country, or the lowest-ping country with the lowest-load server overall
- per-app split tunneling with toggles for running and installed apps in exclude mode (checked apps bypass the VPN) or include mode (only checked apps use the VPN), without restarting the app
- optional `nftables` kill switch (off by default) that blocks outbound internet when the VPN is down while keeping LAN access working
- WireGuard and OpenVPN support, optional start on boot and connect on boot settings, and an optional local SOCKS5 proxy on `127.0.0.1:1080` via `wireproxy` for routing individual browser tabs
- Account tab showing days left on your subscription, expiration date, device profiles, and current session stats, plus optional AirVPN API key support for listing active sessions on the account
- Settings health checks for `bluetit`, the split-tunnel helper, and the `airvpn` group, with a button that copies a redacted diagnostic report to the clipboard
- NetworkManager rule marking `tun0` unmanaged so Plasma stops showing repeated tunnel connect and disconnect notifications

## Requirements

- AirVPN Suite with `bluetit` running, `goldcrest` installed, and your user in the `airvpn` group
- Qt 6, Kirigami 6, `nftables`, and `iproute2` (plus optional `wireguard-tools` for live WireGuard endpoint detection under the kill switch)
- optional `wireproxy` if you want to use the local browser tab SOCKS5 proxy

## Install

### Arch / CachyOS

```bash
git clone https://github.com/Selonium/AirDeck.git
cd AirDeck/packaging/arch
makepkg -si
```

### Prebuilt releases

Download `airdeck-<version>-linux-<arch>.tar.gz` from [GitHub Releases](https://github.com/Selonium/AirDeck/releases) (`x86_64` or `aarch64`), then extract and run the installer:

```bash
tar -xzf airdeck-<version>-linux-<arch>.tar.gz
cd airdeck-<version>-linux-<arch>
./install.sh
```

Note: `./install.sh` only exists inside the extracted release tarball. From a git clone or GitHub source archive, run `./packaging/install.sh` instead. On rolling distributions like Arch or CachyOS, prefer the `PKGBUILD` above so AirDeck links against your system Qt 6 libraries.

### Building from source

Arch / CachyOS dependencies:

```bash
sudo pacman -S rust qt6-base qt6-declarative qt6-shadertools qt6-svg kirigami qqc2-desktop-style libxcb dbus nftables iproute2 cmake lld gcc pkgconf
```

Debian 13+ / Ubuntu dependencies (install current stable Rust via [rustup](https://rustup.rs/), since Debian 13's `apt` `cargo` is too old for `Cargo.lock`):

```bash
sudo apt install build-essential cmake lld pkg-config curl ca-certificates \
  qt6-base-dev qt6-declarative-dev libxcb1-dev libdbus-1-dev libgl-dev \
  qml6-module-org-kde-kirigami qml6-module-org-kde-desktop \
  qml6-module-qtquick-effects nftables iproute2
```

Build and install:

```bash
QMAKE=/usr/bin/qmake6 cargo test
QMAKE=/usr/bin/qmake6 cargo build --release
./packaging/install.sh
```

## Usage

Only one instance runs per session; running `airdeck` again raises the existing popover.

```bash
airdeck                  # launch and show, or raise the running instance
airdeck --tray           # start hidden in the tray (alias: --minimized)
airdeck --tab locations  # open directly to vpn | locations | apps | account | settings
```

## Uninstall

Arch / CachyOS (`PKGBUILD`):

```bash
sudo pacman -R airdeck
```

Prebuilt release or source install:

```bash
sudo systemctl disable --now airdeck-helper.service
sudo rm -f /usr/local/bin/airdeck \
           /usr/local/bin/airdeck-helper \
           /etc/systemd/system/airdeck-helper.service \
           /usr/local/share/applications/airdeck.desktop \
           /etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf
sudo systemctl daemon-reload
sudo systemctl reload NetworkManager 2>/dev/null || true
```
