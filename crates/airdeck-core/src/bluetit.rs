use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, Notify};

static GOLDCREST_MUTEX: OnceLock<AsyncMutex<()>> = OnceLock::new();
static CONNECT_CANCEL: OnceLock<Notify> = OnceLock::new();
static CONNECT_GEN: AtomicU64 = AtomicU64::new(0);

fn cancel_notifier() -> &'static Notify {
    CONNECT_CANCEL.get_or_init(Notify::new)
}

/// Immediately abort any in-flight `goldcrest --air-connect` command without waiting for
/// `GOLDCREST_MUTEX`.
pub fn cancel_connect() {
    CONNECT_GEN.fetch_add(1, Ordering::SeqCst);
    cancel_notifier().notify_waiters();
}

#[derive(Debug, Error)]
pub enum BluetitError {
    #[error("AirVPN Suite (Bluetit) is not installed")]
    NotInstalled,
    #[error("{0}")]
    CommandFailed(String),
    #[error("Connection timed out waiting for VPN tunnel")]
    Timeout,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VpnProtocol {
    WireGuard,
    OpenVpn,
}

impl VpnProtocol {
    pub fn as_arg(&self) -> &'static str {
        match self {
            Self::WireGuard => "wireguard",
            Self::OpenVpn => "openvpn",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::WireGuard => "WireGuard",
            Self::OpenVpn => "OpenVPN",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectionInfo {
    pub server_name: String,
    pub location: String,
    pub protocol: String,
    pub load_pct: Option<u8>,
    pub network_lock: bool,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VpnState {
    Disconnected,
    Connected(ConnectionInfo),
    Unavailable(String),
}

#[derive(Debug, Clone, Default)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserPreferences {
    #[serde(default)]
    pub last_connected_country: Option<String>,
    #[serde(default)]
    pub connect_on_boot: bool,
}

pub fn preferences_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("airdeck")
        .join("preferences.json")
}

pub fn autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("autostart")
        .join("airdeck.desktop")
}

fn parse_autostart_enabled(content: &str) -> bool {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("Hidden=true")
            || trimmed.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        {
            return false;
        }
    }
    true
}

pub fn is_start_on_boot_enabled() -> bool {
    fs::read_to_string(autostart_path())
        .ok()
        .map(|s| parse_autostart_enabled(&s))
        .unwrap_or(false)
}

fn resolve_autostart_exec() -> String {
    if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy();
        if s.starts_with("/usr/local/bin/") || s.starts_with("/usr/bin/") {
            return s.into_owned();
        }
    }
    "airdeck".into()
}

fn build_autostart_desktop(exec_bin: &str) -> String {
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name=AirDeck\n\
GenericName=AirVPN Client\n\
Comment=Native AirVPN tray client\n\
Exec={exec_bin} --tray\n\
Icon=network-vpn\n\
Terminal=false\n\
Categories=Network;Security;\n\
StartupWMClass=airdeck\n\
X-GNOME-Autostart-enabled=true\n"
    )
}

pub fn set_start_on_boot(enabled: bool) -> Result<(), std::io::Error> {
    let path = autostart_path();
    if enabled {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, build_autostart_desktop(&resolve_autostart_exec()))?;
    } else if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn load_preferences() -> UserPreferences {
    fs::read_to_string(preferences_path())
        .ok()
        .and_then(|s| serde_json::from_str::<UserPreferences>(&s).ok())
        .unwrap_or_default()
}

pub fn save_preferences(prefs: &UserPreferences) {
    let path = preferences_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(body) = serde_json::to_string_pretty(prefs) {
        let _ = fs::write(path, body);
    }
}

pub fn goldcrest_rc_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("goldcrest.rc")
}

pub fn load_credentials() -> Credentials {
    let path = goldcrest_rc_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return Credentials::default();
    };
    let mut creds = Credentials::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("");
        let val = parts.next().unwrap_or("").trim();
        match key {
            "air-user" => creds.username = val.to_string(),
            "air-password" => creds.password = val.to_string(),
            _ => {}
        }
    }
    creds
}

pub fn save_credentials(
    username: &str,
    password: &str,
    protocol: VpnProtocol,
) -> Result<(), BluetitError> {
    let path = goldcrest_rc_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut kept_lines = Vec::new();
    if let Ok(existing) = fs::read_to_string(&path) {
        for line in existing.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("air-user ")
                || trimmed.starts_with("air-password ")
                || trimmed.starts_with("air-vpn-type ")
            {
                continue;
            }
            kept_lines.push(line.to_string());
        }
    }

    kept_lines.push(format!("air-user {}", username.trim()));
    kept_lines.push(format!("air-password {}", password.trim()));
    kept_lines.push(format!("air-vpn-type {}", protocol.as_arg()));

    let body = kept_lines.join("\n") + "\n";
    fs::write(&path, body)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn find_goldcrest() -> Option<PathBuf> {
    for p in ["/usr/local/bin/goldcrest", "/usr/bin/goldcrest"] {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    None
}

async fn run_goldcrest(
    args: &[&str],
    timeout: Duration,
    cancel_gen: Option<u64>,
) -> Result<String, BluetitError> {
    let lock = GOLDCREST_MUTEX.get_or_init(|| AsyncMutex::new(()));
    let _guard = if let Some(expected_gen) = cancel_gen {
        tokio::select! {
            g = lock.lock() => g,
            _ = wait_cancelled(expected_gen) => {
                return Err(BluetitError::CommandFailed("Connection cancelled.".into()));
            }
            _ = tokio::time::sleep(timeout) => {
                return Err(BluetitError::Timeout);
            }
        }
    } else {
        tokio::time::timeout(timeout, lock.lock())
            .await
            .map_err(|_| BluetitError::Timeout)?
    };

    for attempt in 0..4 {
        match run_goldcrest_once(args, timeout, cancel_gen).await {
            Ok(out) => return Ok(out),
            Err(BluetitError::CommandFailed(msg))
                if msg.contains("not primary owner") && attempt < 3 =>
            {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

async fn wait_cancelled(expected_gen: u64) {
    let notify = cancel_notifier();
    loop {
        if CONNECT_GEN.load(Ordering::SeqCst) != expected_gen {
            return;
        }
        notify.notified().await;
    }
}

async fn spawn_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
    cancel_gen: Option<u64>,
) -> Result<std::process::Output, BluetitError> {
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn()?;
    if let Some(expected_gen) = cancel_gen {
        if CONNECT_GEN.load(Ordering::SeqCst) != expected_gen {
            return Err(BluetitError::CommandFailed("Connection cancelled.".into()));
        }
        tokio::select! {
            res = child.wait_with_output() => Ok(res?),
            _ = tokio::time::sleep(timeout) => Err(BluetitError::Timeout),
            _ = wait_cancelled(expected_gen) => {
                Err(BluetitError::CommandFailed("Connection cancelled.".into()))
            }
        }
    } else {
        tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| BluetitError::Timeout)?
            .map_err(BluetitError::Io)
    }
}

async fn run_goldcrest_once(
    args: &[&str],
    timeout: Duration,
    cancel_gen: Option<u64>,
) -> Result<String, BluetitError> {
    let bin = find_goldcrest().ok_or(BluetitError::NotInstalled)?;

    let mut direct_cmd = Command::new(&bin);
    direct_cmd.args(args);
    let direct = spawn_with_timeout(&mut direct_cmd, timeout, cancel_gen).await?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&direct.stdout),
        String::from_utf8_lossy(&direct.stderr)
    );

    if direct.status.success()
        && !combined.contains("Permission denied")
        && !combined.contains("not allowed")
    {
        return Ok(combined);
    }

    if combined.contains("not allowed")
        || combined.contains("Permission denied")
        || combined.contains("refused by policy")
        || combined.contains("group")
    {
        if let Ok(user) = std::env::var("USER") {
            let mut cmd = Command::new("sudo");
            cmd.args(["-n", "-u", &user, "-g", "airvpn"]);
            cmd.arg(&bin);
            cmd.args(args);
            if let Ok(out) = spawn_with_timeout(&mut cmd, timeout, cancel_gen).await {
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                if out.status.success() {
                    return Ok(text);
                }
            }
        }
    }

    if direct.status.success() {
        Ok(combined)
    } else {
        Err(BluetitError::CommandFailed(clean_error_message(&combined)))
    }
}

fn clean_error_message(output: &str) -> String {
    if output.contains("refused by policy") {
        return "AirVPN D-Bus access denied. Make sure your user is in the 'airvpn' group, then log out and back in.".into();
    }
    for line in output.lines().rev() {
        let l = line.trim();
        if l.contains("Invalid username or password") {
            return "Invalid AirVPN username or password.".into();
        }
        if let Some(idx) = l.find("ERROR:") {
            return l[idx + 6..].trim().to_string();
        }
        if l.contains("error:") || l.contains("Error:") {
            return strip_timestamp(l);
        }
    }
    output
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(strip_timestamp)
        .unwrap_or_else(|| "Connection failed.".into())
}

fn strip_timestamp(line: &str) -> String {
    // Strip leading "2026-12-26 19:18:14 " if present
    let b = line.as_bytes();
    if b.len() > 20 && b[4] == b'-' && b[7] == b'-' && b[13] == b':' {
        line[20..].trim().to_string()
    } else {
        line.trim().to_string()
    }
}

pub fn read_tun_bytes() -> (u64, u64) {
    let rx = fs::read_to_string("/sys/class/net/tun0/statistics/rx_bytes")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let tx = fs::read_to_string("/sys/class/net/tun0/statistics/tx_bytes")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    (rx, tx)
}

pub async fn query_user_info() -> Result<String, BluetitError> {
    run_goldcrest(&["--air-user-info"], Duration::from_secs(15), None).await
}

pub async fn query_bluetit_stats() -> Result<String, BluetitError> {
    run_goldcrest(&["--bluetit-stats"], Duration::from_secs(8), None).await
}

pub async fn query_status() -> VpnState {
    match run_goldcrest(&["--bluetit-status"], Duration::from_secs(8), None).await {
        Ok(out) => parse_status(&out),
        Err(BluetitError::NotInstalled) => {
            VpnState::Unavailable("AirVPN Bluetit service is not installed.".into())
        }
        Err(e) => VpnState::Unavailable(e.to_string()),
    }
}

pub fn parse_status(out: &str) -> VpnState {
    let lock_enabled = out.contains("Network filter and lock is enabled")
        || out.contains("Session network filter and lock");

    if out.contains("Bluetit is not connected") {
        return VpnState::Disconnected;
    }

    if let Some(line) = out
        .lines()
        .find(|l| l.contains("Connected to AirVPN server") || l.contains("Bluetit is connected"))
    {
        let mut server_name = String::from("AirVPN");
        let mut location = String::new();

        if let Some(rest) = line.split("Connected to AirVPN server ").nth(1) {
            let trimmed = rest.trim();
            let paren_pos = trimmed.find('(');
            let comma_pos = trimmed.find(',');
            match (paren_pos, comma_pos) {
                (Some(p), None) => {
                    server_name = trimmed[..p].trim().to_string();
                    location = trimmed[p + 1..].trim().trim_end_matches(')').trim().to_string();
                }
                (Some(p), Some(c)) if p < c => {
                    server_name = trimmed[..p].trim().to_string();
                    location = trimmed[p + 1..].trim().trim_end_matches(')').trim().to_string();
                }
                (_, Some(c)) => {
                    server_name = trimmed[..c].trim().to_string();
                    location = trimmed[c + 1..]
                        .split("IP address")
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches("(WireGuard)")
                        .trim_end_matches("(OpenVPN)")
                        .trim()
                        .to_string();
                }
                (None, None) => {
                    server_name = trimmed.split_whitespace().next().unwrap_or("AirVPN").to_string();
                }
            }
        }

        let load_pct = out.lines().find_map(|l| {
            let idx = l.find("Load: ")?;
            let after = &l[idx + 6..];
            let pct_end = after.find('%')?;
            after[..pct_end].trim().parse::<u8>().ok()
        });

        let protocol = if out.contains("VPN type: OpenVPN") || line.contains("(OpenVPN)") {
            "OpenVPN".to_string()
        } else {
            "WireGuard".to_string()
        };

        let (rx_bytes, tx_bytes) = read_tun_bytes();
        return VpnState::Connected(ConnectionInfo {
            server_name,
            location,
            protocol,
            load_pct,
            network_lock: lock_enabled,
            rx_bytes,
            tx_bytes,
        });
    }

    VpnState::Disconnected
}

/// Check recent `bluetit` journal lines (if accessible) for an explicit async login/server failure
/// since the current connection attempt started.
async fn check_recent_bluetit_failure() -> Option<String> {
    let out = Command::new("sudo")
        .args(["-n", "journalctl", "-u", "bluetit", "-n", "18", "--no-pager"])
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // Walk backward until `airvpn_start_connection` so we only inspect the latest attempt.
    for line in text.lines().rev() {
        if line.contains("airvpn_start_connection") {
            break;
        }
        if line.contains("Invalid username or password") {
            return Some("Invalid AirVPN username or password.".into());
        }
        if let Some(idx) = line.find("ERROR:") {
            return Some(line[idx + 6..].trim().to_string());
        }
    }
    None
}

/// Atomic connect: disconnects any prior tunnel, triggers connection to `server_name`,
/// and polls until Bluetit confirms the tunnel is genuinely `Connected` or fails.
pub async fn connect_and_wait(
    server_name: &str,
    protocol: VpnProtocol,
    network_lock: bool,
) -> Result<ConnectionInfo, BluetitError> {
    let lock_arg = if network_lock { "on" } else { "off" };
    let attempt_gen = CONNECT_GEN.load(Ordering::SeqCst);

    // Cleanly tear down an existing connection first if one is active.
    if matches!(query_status().await, VpnState::Connected(_)) {
        let _ = run_goldcrest(&["--disconnect"], Duration::from_secs(8), Some(attempt_gen)).await;
        let stop_start = Instant::now();
        while stop_start.elapsed() < Duration::from_secs(8) {
            if CONNECT_GEN.load(Ordering::SeqCst) != attempt_gen {
                return Err(BluetitError::CommandFailed("Connection cancelled.".into()));
            }
            if matches!(query_status().await, VpnState::Disconnected) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }

    let connect_res = run_goldcrest(
        &[
            "--air-connect",
            "--air-vpn-type",
            protocol.as_arg(),
            "--air-server",
            server_name,
            "--network-lock",
            lock_arg,
            "--timeout",
            "15",
            "--async",
        ],
        Duration::from_secs(25),
        Some(attempt_gen),
    )
    .await;

    if let Err(err) = connect_res {
        if matches!(err, BluetitError::Timeout) {
            if let VpnState::Connected(info) = query_status().await {
                return Ok(info);
            }
            let _ = run_goldcrest(&["--disconnect"], Duration::from_secs(8), None).await;
        }
        return Err(err);
    }

    let start = Instant::now();
    let timeout = Duration::from_secs(24);
    let mut saw_attempt = false;

    while start.elapsed() < timeout {
        if CONNECT_GEN.load(Ordering::SeqCst) != attempt_gen {
            return Err(BluetitError::CommandFailed("Connection cancelled.".into()));
        }
        tokio::time::sleep(Duration::from_millis(550)).await;

        match query_status().await {
            VpnState::Connected(info) => return Ok(info),
            VpnState::Unavailable(msg) => return Err(BluetitError::CommandFailed(msg)),
            VpnState::Disconnected => {
                if start.elapsed() >= Duration::from_millis(1200) {
                    if let Some(err) = check_recent_bluetit_failure().await {
                        return Err(BluetitError::CommandFailed(err));
                    }
                }
                if saw_attempt && start.elapsed() >= Duration::from_secs(8) {
                    if let Some(err) = check_recent_bluetit_failure().await {
                        return Err(BluetitError::CommandFailed(err));
                    }
                }
                saw_attempt = true;
            }
        }
    }

    if let VpnState::Connected(info) = query_status().await {
        return Ok(info);
    }
    if let Some(err) = check_recent_bluetit_failure().await {
        let _ = run_goldcrest(&["--disconnect"], Duration::from_secs(8), None).await;
        return Err(BluetitError::CommandFailed(err));
    }
    let _ = run_goldcrest(&["--disconnect"], Duration::from_secs(8), None).await;
    Err(BluetitError::Timeout)
}

/// Atomic disconnect: immediately cancels any in-flight connect command, sends `--disconnect`,
/// and waits until Bluetit confirms `Disconnected`.
pub async fn disconnect_and_wait() -> Result<(), BluetitError> {
    cancel_connect();
    let _ = run_goldcrest(&["--disconnect"], Duration::from_secs(8), None).await;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if matches!(query_status().await, VpnState::Disconnected) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_legacy_preferences_without_connect_on_boot() {
        let prefs: UserPreferences =
            serde_json::from_str(r#"{"last_connected_country":"NL"}"#).expect("should parse");
        assert_eq!(prefs.last_connected_country.as_deref(), Some("NL"));
        assert!(!prefs.connect_on_boot);
    }

    #[test]
    fn builds_and_checks_autostart_desktop_entry() {
        let entry = build_autostart_desktop("/usr/local/bin/airdeck");
        assert!(entry.contains("Exec=/usr/local/bin/airdeck --tray"));
        assert!(entry.contains("X-GNOME-Autostart-enabled=true"));
        assert!(parse_autostart_enabled(&entry));
        assert!(!parse_autostart_enabled("Hidden=true\n"));
        assert!(!parse_autostart_enabled("X-GNOME-Autostart-enabled=false\n"));
    }

    #[test]
    fn formats_dbus_policy_refusal_cleanly() {
        let msg = clean_error_message(
            "DBusConnectorException: DBusConnector: request name error \"org.airvpn.client\" - Request to own name refused by policy",
        );
        assert_eq!(
            msg,
            "AirVPN D-Bus access denied. Make sure your user is in the 'airvpn' group, then log out and back in."
        );
    }

    #[test]
    fn parses_bluetit_status_parenthesized_city_country() {
        let sample = "\
2026-12-26 19:18:13 OpenVPN core 3.12 AirVPN (20260514) linux x86_64 64-bit
2026-12-26 19:18:13 Network filter and lock is enabled, using nftables.
2026-12-26 19:18:14 Connected to AirVPN server Hunor (Riga, Latvia)
2026-12-26 19:18:14 Users: 269 - Load: 11% - Bandwidth: 2.37 Gbit/s - Max: 20.00 Gbit/s
2026-12-26 19:18:14 VPN type: WireGuard - Cipher: CHACHA20-POLY1305
";
        match parse_status(sample) {
            VpnState::Connected(info) => {
                assert_eq!(info.server_name, "Hunor");
                assert_eq!(info.location, "Riga, Latvia");
                assert_eq!(info.protocol, "WireGuard");
                assert_eq!(info.load_pct, Some(11));
                assert!(info.network_lock);
            }
            other => panic!("expected Connected, got {other:?}"),
        }
    }
}
