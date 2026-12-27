use std::path::PathBuf;
use tokio::process::Command;

pub const TAB_PROXY_ADDR: &str = "127.0.0.1:1080";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabProxyStatus {
    pub active: bool,
    pub wireproxy_installed: bool,
    pub config_exists: bool,
    pub config_path: PathBuf,
    pub listen_addr: String,
}

pub fn tab_proxy_config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("airdeck")
        .join("tab-vpn.conf")
}

pub async fn query_tab_proxy_status() -> TabProxyStatus {
    let config_path = tab_proxy_config_path();
    let config_exists = config_path.exists();
    let wireproxy_installed = PathBuf::from("/usr/bin/wireproxy").exists()
        || PathBuf::from("/usr/local/bin/wireproxy").exists();

    let active = is_wireproxy_running().await;

    TabProxyStatus {
        active,
        wireproxy_installed,
        config_exists,
        config_path,
        listen_addr: TAB_PROXY_ADDR.to_string(),
    }
}

async fn is_wireproxy_running() -> bool {
    if let Ok(out) = Command::new("pgrep")
        .args(["-f", "wireproxy.*tab-vpn.conf"])
        .output()
        .await
    {
        if out.status.success() {
            return true;
        }
    }
    if let Ok(out) = Command::new("systemctl")
        .args(["is-active", "airvpn-vpn-proxy.service"])
        .output()
        .await
    {
        if String::from_utf8_lossy(&out.stdout).trim() == "active" {
            return true;
        }
    }
    false
}

pub async fn toggle_tab_proxy(enable: bool) -> Result<(), String> {
    let config_path = tab_proxy_config_path();
    if enable {
        if !config_path.exists() {
            return Err(format!(
                "No WireGuard config found at {}. Import an AirVPN WireGuard .conf first.",
                config_path.display()
            ));
        }
        let bin = if PathBuf::from("/usr/bin/wireproxy").exists() {
            "/usr/bin/wireproxy"
        } else if PathBuf::from("/usr/local/bin/wireproxy").exists() {
            "/usr/local/bin/wireproxy"
        } else {
            return Err("wireproxy is not installed (install with: sudo pacman -S wireproxy or apt)".into());
        };
        Command::new(bin)
            .args(["-c", &config_path.to_string_lossy()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to start Browser Tab VPN: {e}"))?;
        Ok(())
    } else {
        let _ = Command::new("pkill")
            .args(["-f", "wireproxy.*tab-vpn.conf"])
            .output()
            .await;
        Ok(())
    }
}
