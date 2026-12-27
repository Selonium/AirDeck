<div align="center">

# AirDeck

*A clean, native Linux client for AirVPN*

[![CI](https://img.shields.io/github/actions/workflow/status/Selonium/AirDeck/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Selonium/AirDeck/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Selonium/AirDeck?style=flat-square)](https://github.com/Selonium/AirDeck/releases)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](Cargo.toml)

[Features](#features) • [Install](#install) • [Usage](#usage) • [Uninstall](#uninstall)

</div>

AirDeck is a Mullvad-style tray client for AirVPN on Linux that blends natively into KDE Plasma (and falls back cleanly on other desktops). Built with Rust, Qt 6 / Kirigami 6, and AirVPN's Bluetit daemon, it gives you fast location switching, one-click split tunneling, and a real kill switch without fighting terminal flags.

## Features

- **Easy Split Tunneling** — Simple toggle switches for running and installed apps, with both **Exclude mode** (selected apps bypass the VPN) and **Include mode** (only selected apps use the VPN). No terminal wrappers or restarting your browser.
- **Smart Auto-Selection** — Automatically picks the lowest-load server in your chosen country, or the fastest country and lowest-load server overall.
- **Country & Server List** — Browse and search 250+ AirVPN servers and countries, sorted by ping, server load, or name (cached for offline use).
- **Kill Switch** — Optional always-on kill switch (off by default) that blocks internet access whenever the VPN is disconnected, while keeping LAN access and bypassed apps working.
- **Tray Popover & Quick Connect** — Left-click the tray icon to open AirDeck above your taskbar; right-click for one-click Quick Connect to your last country or quick country switching. Runs in the background as a single instance.
- **Native Desktop Look** — Automatically follows your KDE Plasma theme, colors, fonts, and icons (including glass/translucent themes), with a clean `Fusion` fallback on other desktop environments.
- **Account Stats** — Dedicated Account page showing subscription days left, expiration date, device profiles, and live session stats (uptime, data transferred, peak speeds, tunnel cipher, endpoint, DNS), plus optional AirVPN API key support for viewing all active devices across your account.
- **Flexible Settings** — Switch between WireGuard and OpenVPN, manage split tunnel mode and kill switch, and optionally toggle a local SOCKS5 proxy (`127.0.0.1:1080`) for routing individual browser tabs.

AirDeck also installs a small NetworkManager rule so Plasma stops spamming `tun0` connect/disconnect popups while leaving normal Wi-Fi and Ethernet notifications alone.

## Requirements

- **AirVPN Suite** with `bluetit` running, `goldcrest` installed, and your user in the `airvpn` group.
- **Qt 6 / Kirigami 6**, `nftables`, and `iproute2` (plus optional `wireguard-tools` for live endpoint detection under the Kill Switch).
- Optional: **`wireproxy`** if you want the per-tab browser SOCKS5 proxy.

## Install

### Arch / CachyOS (`PKGBUILD`)

```bash
git clone https://github.com/Selonium/AirDeck.git
cd AirDeck/packaging/arch
makepkg -si
```

### Prebuilt Releases

Download `airdeck-<version>-linux-<arch>.tar.gz` from [GitHub Releases](https://github.com/Selonium/AirDeck/releases) (`x86_64` or `aarch64`), then extract and run the installer:

```bash
tar -xzf airdeck-<version>-linux-<arch>.tar.gz
cd airdeck-<version>-linux-<arch>
./install.sh
```

> [!NOTE]
> `./install.sh` is included inside each extracted **prebuilt** release tarball — it is not at the root of a source checkout or GitHub's "Source code" archive. From a source checkout, use `./packaging/install.sh` instead. On rolling distros like Arch or CachyOS, prefer the `PKGBUILD` above so AirDeck links against your system Qt 6 version.

<details>
<summary><b>Build from Source</b></summary>

**Arch / CachyOS dependencies:**
```bash
sudo pacman -S rust qt6-base qt6-declarative qt6-shadertools qt6-svg kirigami qqc2-desktop-style libxcb dbus nftables iproute2 cmake lld gcc pkgconf
```

**Debian 13+ / Ubuntu dependencies** (install current stable Rust via [rustup](https://rustup.rs/), since Debian 13's `apt` `cargo` is too old for `Cargo.lock`):
```bash
sudo apt install build-essential cmake lld pkg-config curl ca-certificates \
  qt6-base-dev qt6-declarative-dev libxcb1-dev libdbus-1-dev libgl-dev \
  qml6-module-org-kde-kirigami qml6-module-org-kde-desktop \
  qml6-module-qtquick-effects nftables iproute2
```

**Build & install:**
```bash
QMAKE=/usr/bin/qmake6 cargo test
QMAKE=/usr/bin/qmake6 cargo build --release
./packaging/install.sh
```

</details>

## Usage

Only one AirDeck instance runs per session; launching it again raises the existing popover.

```bash
airdeck                  # Launch and show (or raise the existing instance)
airdeck --tray           # Start hidden in the system tray (alias: --minimized)
airdeck --tab locations  # Open directly to vpn | locations | apps | account | settings
```

## Uninstall

**Arch / CachyOS (`PKGBUILD`):**
```bash
sudo pacman -R airdeck
```

**Prebuilt release or source install:**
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
