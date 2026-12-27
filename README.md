# AirDeck

A native Linux AirVPN client written in Rust with a **Qt 6 + Kirigami 6 (`cxx-qt`)** tray popover UI, backed by AirVPN's **Bluetit** daemon and a privileged **cgroup v2 + nftables** split-tunneling helper (`airdeck-helper`).

Because the interface is built from stock Qt Quick Controls and Kirigami components, it renders natively with your active KDE Plasma style, color scheme, fonts, icon theme, and window styling—and falls back cleanly to Qt's `Fusion` style on other desktop environments.

## Features

- **Tray Popover (`ksni`):** Left-click the shield icon to toggle a rounded popover anchored directly to the taskbar (Mullvad-style); closing hides it to the tray. Right-click offers **Quick Connect** (lowest-load server in your last connected country), country switching, disconnect, and quit.
- **Smart Location Selector:** Pulls the live AirVPN server manifest (250+ servers), probes latencies concurrently, supports instant search, and sorts by **Ping**, **Load**, or **Name**. Automatic mode selects the lowest-load server in your chosen country—or the lowest-load server in the lowest-ping country overall.
- **Seamless Blacklist Split Tunneling ("Apps Bypassing VPN"):** Toggle switches for running and installed desktop apps. `airdeck-helper` migrates entire process trees (including browser and KDE worker processes) into `/sys/fs/cgroup/airdeck-bypass`, marks traffic with `nftables` (`0x616972`) into policy routing table `51820`, handles IPv6 fallback and Bluetit DNS exemptions, and flushes stale keep-alive sockets (`ss -K`) so browsers switch routes immediately without restarting.
- **Settings & Desktop Integration:**
  - WireGuard / OpenVPN protocol selection and Kill Switch (Network Lock) control.
  - AirVPN credentials stored in `~/.config/goldcrest.rc`.
  - Optional per-tab browser SOCKS5 proxy (`127.0.0.1:1080` via `wireproxy`).
  - Installs `/etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf` so NetworkManager / Plasma stops emitting `tun0` connect/disconnect popups while keeping Wi-Fi/Ethernet notifications intact.

## Workspace Layout

- `crates/airdeck-core` — AirVPN manifest client, latency prober, smart server selection, Bluetit/Goldcrest wrapper, desktop/running app scanner, helper IPC, and `wireproxy` status helpers.
- `crates/airdeck-helper` — Privileged systemd daemon managing cgroup v2 membership, `nftables` marks, policy routing, and socket flushing.
- `crates/airdeck-ui` — Rust + `cxx-qt` Qt 6 / Kirigami 6 tray popover UI and `ksni` StatusNotifierItem tray.
- `packaging/` — `install.sh`, `airdeck-helper.service`, `airdeck.desktop`, and `99-airdeck-unmanaged.conf`.

## Requirements

### Runtime
- **AirVPN Suite** with `bluetit` running and `goldcrest` installed, and your user in the `airvpn` group.
- Linux kernel with **cgroup v2**, **nftables**, and **iproute2** (`ip`, `ss`).
- Optional: **`wireproxy`** for the per-tab browser SOCKS5 proxy (`127.0.0.1:1080`).

### Build & Runtime Packages
- **Arch / CachyOS:**
  ```bash
  sudo pacman -S rust qt6-base qt6-declarative qt6-shadertools qt6-svg kirigami qqc2-desktop-style cmake lld gcc
  ```
- **Debian 13+ / Ubuntu:**
  ```bash
  sudo apt install cargo qt6-base-dev qt6-declarative-dev \
    qml6-module-org-kde-kirigami qml6-module-org-kde-desktop \
    qml6-module-qtquick-effects libxcb1-dev cmake lld g++
  ```
  *(Pass `QMAKE=/usr/bin/qmake6` when building on Debian/Ubuntu.)*

## Install from GitHub Releases

Prebuilt archives are published on [GitHub Releases](https://github.com/Selonium/AirDeck/releases) for all Linux architectures that support KDE Plasma 6: **`x86_64`**, **`aarch64`**, **`armv7`**, **`riscv64`**, and **`ppc64le`**.

```bash
tar -xzf airdeck-v0.1.0-linux-x86_64.tar.gz
cd airdeck-v0.1.0-linux-x86_64
./install.sh
```

*(Replace `x86_64` with your architecture, and make sure the runtime Qt 6 / Kirigami packages listed above are installed.)*

## Build & Install

### Arch / CachyOS (`PKGBUILD`)

```bash
git clone https://github.com/Selonium/AirDeck.git
cd AirDeck/packaging/arch
makepkg -si
```

### From Source

```bash
QMAKE=/usr/bin/qmake6 cargo test
QMAKE=/usr/bin/qmake6 cargo build --release
./packaging/install.sh
```

`packaging/install.sh` installs:
- `/usr/local/bin/airdeck`
- `/usr/local/bin/airdeck-helper`
- `/etc/systemd/system/airdeck-helper.service` (enabled and started)
- `/usr/local/share/applications/airdeck.desktop`
- `/etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf` (when `/etc/NetworkManager/conf.d` exists, then reloads `NetworkManager`)

## Usage

```bash
airdeck                  # Launch and show the tray icon
airdeck --tray           # Start hidden in the system tray (alias: --minimized)
airdeck --tab locations  # Open directly to vpn | locations | apps | settings
```

## Uninstall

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

## License

GPL-3.0-or-later
