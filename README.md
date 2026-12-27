# AirDeck

A native Linux AirVPN client written in Rust with a **Qt 6 + Kirigami 6 (`cxx-qt`)** tray popover UI, backed by AirVPN's **Bluetit** daemon and a privileged **cgroup v2 + nftables** helper (`airdeck-helper`).

Because the interface is built from stock Qt Quick Controls and Kirigami components, it renders natively with your active KDE Plasma style, color scheme, fonts, and icon theme—including translucent/glass themes—and falls back cleanly to Qt's `Fusion` style on other desktop environments.

## Features

- **Tray Popover (`ksni`):** Left-click the shield icon to toggle a popover anchored to the taskbar on the active monitor (clearing KDE Plasma floating panels); closing hides it to the tray. Right-click offers **Quick Connect** (lowest-load server in your last connected country), country switching, disconnect, and quit.
- **Smart Location Selector:** Pulls the live AirVPN server manifest (250+ servers), caches it to `~/.config/airdeck/servers.json` for offline use, probes latencies concurrently, supports instant search, and sorts by **Ping**, **Load**, or **Name**. Automatic mode selects the lowest-load server in your chosen country—or the lowest-load server in the lowest-ping country overall.
- **Seamless Blacklist Split Tunneling ("Apps Bypassing VPN"):** Toggle switches for running and installed desktop apps. `airdeck-helper` migrates entire process trees (including browser and KDE worker processes) into `/sys/fs/cgroup/airdeck-bypass`, marks traffic with `nftables` (`0x616972`) into policy routing table `51820`, handles IPv6 fallback and Bluetit DNS exemptions, and flushes stale keep-alive sockets (`ss -K`) so browsers switch routes immediately without restarting.
- **Always-On Kill Switch:** Optional `nftables` kill switch (`table inet airdeck_killswitch`, **off by default**) enforced by `airdeck-helper`. When enabled, it blocks all non-VPN outbound traffic—even while disconnected—while still allowing loopback, LAN, split-tunnel bypassed apps, AirVPN's direct IP bootstrap servers, and active/target AirVPN server entry IPs.
- **Settings & Desktop Integration:**
  - WireGuard / OpenVPN protocol selection with Bluetit/Goldcrest timeout and instant Cancel handling.
  - AirVPN credentials stored in `~/.config/goldcrest.rc`.
  - Optional per-tab browser SOCKS5 proxy (`127.0.0.1:1080` via `wireproxy`).
  - Installs `/etc/NetworkManager/conf.d/99-airdeck-unmanaged.conf` so NetworkManager / Plasma stops emitting `tun0` connect/disconnect popups while keeping Wi-Fi/Ethernet notifications intact.

## Workspace Layout

- `crates/airdeck-core` — AirVPN manifest client & cache, latency prober, smart server selection, Bluetit/Goldcrest wrapper, desktop/running app scanner, helper IPC, and `wireproxy` status helpers.
- `crates/airdeck-helper` — Privileged systemd daemon managing cgroup v2 membership, `nftables` split-tunnel marks, always-on kill switch rules, policy routing, and socket flushing.
- `crates/airdeck-ui` — Rust + `cxx-qt` Qt 6 / Kirigami 6 tray popover UI, single-instance lock (`instance.rs`), X11 placement/shadow helper (`cpp/app.cpp`), and `ksni` StatusNotifierItem tray.
- `packaging/` — `install.sh`, `airdeck-helper.service`, `airdeck.desktop`, and `99-airdeck-unmanaged.conf`.
- `packaging/arch/` — Arch Linux / AUR-ready `PKGBUILD`, `airdeck.install`, and `.SRCINFO`.

## Requirements

### Runtime
- **AirVPN Suite** with `bluetit` running and `goldcrest` installed, and your user in the `airvpn` group.
- Linux kernel with **cgroup v2**, **nftables**, and **iproute2** (`ip`, `ss`).
- Optional: **`wireguard-tools`** (`wg`) for detecting live WireGuard peer endpoints under the Kill Switch, and **`wireproxy`** for the per-tab browser SOCKS5 proxy (`127.0.0.1:1080`).

### Build & Runtime Packages
- **Arch / CachyOS:**
  ```bash
  sudo pacman -S rust qt6-base qt6-declarative qt6-shadertools qt6-svg kirigami qqc2-desktop-style libxcb dbus nftables iproute2 cmake lld gcc pkgconf
  ```
- **Debian 13+ / Ubuntu:**
  ```bash
  sudo apt install build-essential cmake lld pkg-config curl ca-certificates \
    qt6-base-dev qt6-declarative-dev libxcb1-dev libdbus-1-dev libgl-dev \
    qml6-module-org-kde-kirigami qml6-module-org-kde-desktop \
    qml6-module-qtquick-effects nftables iproute2
  ```
  Debian 13's `apt` `cargo` (`1.85.1`) is too old for the pinned crates in `Cargo.lock`—install current stable Rust via [rustup](https://rustup.rs/) and pass `QMAKE=/usr/bin/qmake6` when building.

## Install from GitHub Releases

Prebuilt archives are built by GitHub Actions and published on [GitHub Releases](https://github.com/Selonium/AirDeck/releases) for all five Linux architectures that support KDE Plasma 6 in Debian Trixie: **`x86_64`**, **`aarch64`**, **`armv7`**, **`riscv64`**, and **`ppc64le`**.

```bash
tar -xzf airdeck-v0.1.0-linux-x86_64.tar.gz
cd airdeck-v0.1.0-linux-x86_64
./install.sh
```

> **Note:** `./install.sh` is located at the root of each extracted **prebuilt** `airdeck-<tag>-linux-<arch>.tar.gz` release archive—it is **not** at the root of a source checkout or GitHub's "Source code" archive. From a source checkout, use `./packaging/install.sh` instead.

*(Replace `x86_64` with your architecture, and make sure the runtime Qt 6 / Kirigami / `nftables` / `iproute2` packages listed above are installed. On rolling distros like Arch/CachyOS, prefer the `PKGBUILD` below so AirDeck links against your system Qt 6 version.)*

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

Only one `airdeck` instance runs per user session (enforced via `$XDG_RUNTIME_DIR/airdeck.lock` and `airdeck.sock`). Running `airdeck` again while it's already running raises the existing popover instead of opening a duplicate process.

```bash
airdeck                  # Launch and show the tray icon (or raise existing instance)
airdeck --tray           # Start hidden in the system tray (alias: --minimized)
airdeck --tab locations  # Open directly to vpn | locations | apps | settings
```

## Uninstall

- **Installed via `PKGBUILD` (Arch / CachyOS):**
  ```bash
  sudo pacman -R airdeck
  ```
- **Installed via `./packaging/install.sh` or a prebuilt release archive:**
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
