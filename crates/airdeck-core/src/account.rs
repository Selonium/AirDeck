use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

pub const AIRVPN_USERINFO_URL: &str = "https://airvpn.org/api/userinfo/";

pub fn api_key_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("airdeck")
        .join("api_key")
}

pub fn load_api_key() -> String {
    fs::read_to_string(api_key_path())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn save_api_key(key: &str) -> Result<(), std::io::Error> {
    let path = api_key_path();
    let trimmed = key.trim();
    if trimmed.is_empty() {
        if path.exists() {
            fs::remove_file(&path)?;
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, format!("{trimmed}\n"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveDeviceSession {
    pub device_name: String,
    pub server_name: String,
    pub server_location: String,
    pub vpn_ip: String,
    pub exit_ip: String,
    pub connected_since: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserAccountInfo {
    pub username: String,
    pub expiration_date: String,
    pub expiration_unix: Option<i64>,
    pub days_left: Option<i64>,
    pub device_keys: Vec<String>,
    pub premium: Option<bool>,
    pub register_date: Option<String>,
    pub credits: Option<String>,
    pub max_devices: u32,
    pub sessions: Vec<ActiveDeviceSession>,
    pub api_error: Option<String>,
}

impl Default for UserAccountInfo {
    fn default() -> Self {
        Self {
            username: String::new(),
            expiration_date: String::new(),
            expiration_unix: None,
            days_left: None,
            device_keys: Vec::new(),
            premium: None,
            register_date: None,
            credits: None,
            max_devices: 5,
            sessions: Vec::new(),
            api_error: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionStats {
    pub server: String,
    pub key_name: String,
    pub vpn_type: String,
    pub cipher: String,
    pub server_ip: String,
    pub port: String,
    pub protocol: String,
    pub pushed_dns: String,
    pub uptime: String,
    pub started_at: String,
    pub transferred_in: String,
    pub transferred_out: String,
    pub current_rate_in: String,
    pub current_rate_out: String,
    pub max_rate_in: String,
    pub max_rate_out: String,
    pub server_users: Option<u32>,
    pub server_load: Option<u8>,
    pub server_bw: String,
}

fn strip_timestamp(line: &str) -> &str {
    let b = line.as_bytes();
    if b.len() > 20 && b[4] == b'-' && b[7] == b'-' && b[13] == b':' {
        line[20..].trim()
    } else {
        line.trim()
    }
}

fn parse_in_out(rest: &str) -> (String, String) {
    let mut in_val = String::new();
    let mut out_val = String::new();
    for part in rest.split(',') {
        let p = part.trim();
        if let Some(v) = p.strip_prefix("In ") {
            in_val = v.trim().to_string();
        } else if let Some(v) = p.strip_prefix("Out ") {
            out_val = v.trim().to_string();
        }
    }
    (in_val, out_val)
}

/// Parse `goldcrest --air-user-info` output into `UserAccountInfo`.
pub fn parse_air_user_info(output: &str) -> Option<UserAccountInfo> {
    let mut info = UserAccountInfo::default();
    let mut found_any = false;
    let mut in_keys_header = false;
    let mut reading_keys = false;

    for raw in output.lines() {
        let line = strip_timestamp(raw.trim());
        if line.is_empty() {
            if reading_keys {
                reading_keys = false;
                in_keys_header = false;
            }
            continue;
        }
        if let Some(v) = line.strip_prefix("Username:") {
            info.username = v.trim().to_string();
            found_any = true;
            continue;
        }
        if let Some(v) = line.strip_prefix("Expiration date (Unix timestamp):") {
            info.expiration_unix = v.trim().parse::<i64>().ok();
            found_any = true;
            continue;
        }
        if let Some(v) = line.strip_prefix("Expiration date:") {
            info.expiration_date = v.trim().to_string();
            found_any = true;
            continue;
        }
        if let Some(v) = line.strip_prefix("Days to expiration date:") {
            info.days_left = v.trim().parse::<i64>().ok();
            found_any = true;
            continue;
        }
        if line.starts_with("User Keys") {
            in_keys_header = true;
            continue;
        }
        if in_keys_header && line.chars().all(|c| c == '-') && line.len() >= 4 {
            reading_keys = true;
            in_keys_header = false;
            continue;
        }
        if reading_keys {
            info.device_keys.push(line.to_string());
        }
    }

    if found_any { Some(info) } else { None }
}

/// Parse `goldcrest --bluetit-stats` output into `SessionStats`.
pub fn parse_bluetit_stats(output: &str) -> Option<SessionStats> {
    let mut st = SessionStats::default();
    let mut connected = false;

    for raw in output.lines() {
        let line = strip_timestamp(raw.trim());
        if line.is_empty() {
            continue;
        }
        if let Some(v) = line.strip_prefix("Connected to AirVPN server ") {
            st.server = v.trim().to_string();
            connected = true;
        } else if line.starts_with("Users:") {
            for part in line.split(" - ") {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("Users:") {
                    st.server_users = v.trim().parse::<u32>().ok();
                } else if let Some(v) = p.strip_prefix("Load:") {
                    st.server_load = v.trim().trim_end_matches('%').trim().parse::<u8>().ok();
                } else if let Some(v) = p.strip_prefix("Bandwidth:") {
                    st.server_bw = v.trim().to_string();
                }
            }
        } else if line.starts_with("AirVPN user:") {
            for part in line.split(" - ") {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("Key:") {
                    st.key_name = v.trim().to_string();
                }
            }
        } else if line.starts_with("VPN type:") {
            for part in line.split(" - ") {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("VPN type:") {
                    st.vpn_type = v.trim().to_string();
                } else if let Some(v) = p.strip_prefix("Cipher:") {
                    st.cipher = v.trim().to_string();
                }
            }
        } else if line.starts_with("Server IP address:") {
            for part in line.split(" - ") {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("Server IP address:") {
                    st.server_ip = v.trim().to_string();
                } else if let Some(v) = p.strip_prefix("Port:") {
                    st.port = v.trim().to_string();
                } else if let Some(v) = p.strip_prefix("Protocol:") {
                    st.protocol = v.trim().to_string();
                }
            }
        } else if let Some(v) = line.strip_prefix("Pushed DNS:") {
            st.pushed_dns = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Connection time:") {
            st.uptime = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Connection started at:") {
            st.started_at = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Transferred data:") {
            let (i, o) = parse_in_out(v.trim());
            st.transferred_in = i;
            st.transferred_out = o;
        } else if let Some(v) = line.strip_prefix("Current rate:") {
            let (i, o) = parse_in_out(v.trim());
            st.current_rate_in = i;
            st.current_rate_out = o;
        } else if let Some(v) = line.strip_prefix("Maximum rate:") {
            let (i, o) = parse_in_out(v.trim());
            st.max_rate_in = i;
            st.max_rate_out = o;
        }
    }

    if connected { Some(st) } else { None }
}

fn json_str(obj: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(v) = obj.get(*k) {
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            } else if let Some(n) = v.as_i64() {
                return n.to_string();
            } else if let Some(f) = v.as_f64() {
                return f.to_string();
            }
        }
    }
    String::new()
}

fn json_i64(obj: &Value, key: &str) -> Option<i64> {
    let v = obj.get(key)?;
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn json_u64(obj: &Value, key: &str) -> u64 {
    let Some(v) = obj.get(key) else {
        return 0;
    };
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        .unwrap_or(0)
}

/// Parse AirVPN Web API `/api/userinfo/` JSON response.
pub fn parse_web_userinfo_json(body: &str) -> Result<UserAccountInfo, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("Invalid API response: {e}"))?;
    let result = v.get("result").and_then(Value::as_str).unwrap_or("");
    if result != "ok" {
        let msg = v
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("AirVPN API returned an error.");
        return Err(msg.to_string());
    }

    let user = v.get("user").unwrap_or(&Value::Null);
    let mut info = UserAccountInfo {
        username: json_str(user, &["login", "username"]),
        expiration_date: json_str(user, &["expiration_date"]),
        expiration_unix: json_i64(user, "expiration_unix"),
        days_left: json_i64(user, "expiration_days"),
        premium: user.get("premium").and_then(|p| {
            p.as_bool().or_else(|| match p.as_i64() {
                Some(1) => Some(true),
                Some(0) => Some(false),
                _ => p.as_str().and_then(|s| match s {
                    "true" | "1" => Some(true),
                    "false" | "0" => Some(false),
                    _ => None,
                }),
            })
        }),
        register_date: {
            let s = json_str(user, &["register_date"]);
            if s.is_empty() { None } else { Some(s) }
        },
        credits: {
            let s = json_str(user, &["credits"]);
            if s.is_empty() { None } else { Some(s) }
        },
        max_devices: 5,
        ..Default::default()
    };

    let sessions_arr = v
        .get("sessions")
        .and_then(Value::as_array)
        .or_else(|| user.get("sessions").and_then(Value::as_array));
    if let Some(arr) = sessions_arr {
        for s in arr {
            let country = json_str(s, &["server_country"]);
            let location = json_str(s, &["server_location"]);
            let server_location = match (location.is_empty(), country.is_empty()) {
                (false, false) => format!("{location}, {country}"),
                (false, true) => location,
                (true, false) => country,
                (true, true) => String::new(),
            };
            info.sessions.push(ActiveDeviceSession {
                device_name: json_str(s, &["device_name", "device"]),
                server_name: json_str(s, &["server_name"]),
                server_location,
                vpn_ip: json_str(s, &["vpn_ipv4", "vpn_ip"]),
                exit_ip: json_str(s, &["exit_ipv4", "exit_ip"]),
                connected_since: json_str(s, &["connected_since_date", "connected_since"]),
                bytes_in: json_u64(s, "bytes_write"),
                bytes_out: json_u64(s, "bytes_read"),
            });
        }
    }

    Ok(info)
}

pub async fn fetch_web_userinfo(api_key: &str) -> Result<UserAccountInfo, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("AirDeck/0.1")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(AIRVPN_USERINFO_URL)
        .query(&[("format", "json"), ("key", api_key.trim())])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("AirVPN API HTTP {status}"));
    }
    parse_web_userinfo_json(&body)
}

/// Merge zero-config `goldcrest --air-user-info` with optional AirVPN Web API `userinfo`.
pub fn merge_account_info(
    goldcrest: Option<UserAccountInfo>,
    web: Option<UserAccountInfo>,
    api_error: Option<String>,
) -> Option<UserAccountInfo> {
    match (goldcrest, web) {
        (Some(mut g), Some(w)) => {
            if g.username.is_empty() {
                g.username = w.username;
            }
            if g.expiration_date.is_empty() {
                g.expiration_date = w.expiration_date;
            }
            if g.expiration_unix.is_none() {
                g.expiration_unix = w.expiration_unix;
            }
            if g.days_left.is_none() {
                g.days_left = w.days_left;
            }
            if g.device_keys.is_empty() {
                g.device_keys = w.device_keys;
            }
            g.premium = w.premium;
            g.register_date = w.register_date;
            g.credits = w.credits;
            g.sessions = w.sessions;
            g.api_error = api_error;
            Some(g)
        }
        (Some(mut g), None) => {
            g.api_error = api_error;
            Some(g)
        }
        (None, Some(mut w)) => {
            w.api_error = api_error;
            Some(w)
        }
        (None, None) => None,
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_goldcrest_air_user_info() {
        let sample = "\
Goldcrest - AirVPN Bluetit Client 2.2.0 - 15 October 2026

2026-12-27 13:18:13 Bluetit options successfully reset
2026-12-27 13:18:14 ** Information about AirVPN user bigsis **
2026-12-27 13:18:14 
2026-12-27 13:18:14 Username: bigsis
2026-12-27 13:18:14 Expiration date (Unix timestamp): 1892912698
2026-12-27 13:18:14 Expiration date: 2029-12-25 17:04:58
2026-12-27 13:18:14 Days to expiration date: 1094
2026-12-27 13:18:14 
2026-12-27 13:18:14 User Keys (Device Profiles)                     
2026-12-27 13:18:14 ------------------------------------------------
2026-12-27 13:18:14 Default                                         
2026-12-27 13:18:14 ShamrockP2P                                     
";
        let info = parse_air_user_info(sample).expect("should parse user info");
        assert_eq!(info.username, "bigsis");
        assert_eq!(info.expiration_unix, Some(1892912698));
        assert_eq!(info.expiration_date, "2029-12-25 17:04:58");
        assert_eq!(info.days_left, Some(1094));
        assert_eq!(info.device_keys, vec!["Default", "ShamrockP2P"]);
    }

    #[test]
    fn parses_goldcrest_bluetit_stats() {
        let sample = "\
2026-12-27 13:18:15 ----------------------
2026-12-27 13:18:15 Connected to AirVPN server Piautos (Alblasserdam, Netherlands)
2026-12-27 13:18:15 Users: 484 - Load: 37% - Bandwidth: 7.53 Gbit/s - Max: 20.00 Gbit/s
2026-12-27 13:18:15 AirVPN user: bigsis - Key: Default
2026-12-27 13:18:15 VPN type: WireGuard - Cipher: CHACHA20-POLY1305 - Connection mode: asynchronous
2026-12-27 13:18:15 Server IP address: 134.19.178.166 - Port: 1637 - Protocol: UDPv4
2026-12-27 13:18:15 Pushed DNS: 10.128.0.1 (IPv4) fd7d:76ee:e68f:a993::1 (IPv6)
2026-12-27 13:18:15 Connection time: 00:21:16
2026-12-27 13:18:15 Connection started at: Sun, 27 December 2026 12:56:58
2026-12-27 13:18:15 Transferred data: In 109.74 MB, Out 30.62 MB
2026-12-27 13:18:15 Current rate: In 656 bit/s, Out 1.06 Kbit/s
2026-12-27 13:18:15 Maximum rate: In 3.76 Mbit/s, Out 775.04 Kbit/s
";
        let st = parse_bluetit_stats(sample).expect("should parse stats");
        assert_eq!(st.server, "Piautos (Alblasserdam, Netherlands)");
        assert_eq!(st.server_users, Some(484));
        assert_eq!(st.server_load, Some(37));
        assert_eq!(st.server_bw, "7.53 Gbit/s");
        assert_eq!(st.key_name, "Default");
        assert_eq!(st.vpn_type, "WireGuard");
        assert_eq!(st.cipher, "CHACHA20-POLY1305");
        assert_eq!(st.server_ip, "134.19.178.166");
        assert_eq!(st.port, "1637");
        assert_eq!(st.protocol, "UDPv4");
        assert_eq!(st.uptime, "00:21:16");
        assert_eq!(st.transferred_in, "109.74 MB");
        assert_eq!(st.transferred_out, "30.62 MB");
        assert_eq!(st.max_rate_in, "3.76 Mbit/s");
        assert_eq!(st.max_rate_out, "775.04 Kbit/s");
    }

    #[test]
    fn parses_web_userinfo_json_with_sessions() {
        let body = r#"{
            "result": "ok",
            "user": {
                "login": "bigsis",
                "premium": true,
                "register_date": "2024-01-10 12:00:00",
                "expiration_date": "2029-12-25 17:04:58",
                "expiration_unix": 1892912698,
                "expiration_days": 1094,
                "credits": "10.00"
            },
            "sessions": [
                {
                    "device_name": "Default",
                    "server_name": "Piautos",
                    "server_location": "Alblasserdam",
                    "server_country": "Netherlands",
                    "vpn_ipv4": "10.134.47.13",
                    "exit_ipv4": "134.19.178.166",
                    "connected_since_date": "2026-12-27 12:56:58",
                    "bytes_read": 32100000,
                    "bytes_write": 115000000
                }
            ]
        }"#;
        let info = parse_web_userinfo_json(body).expect("should parse web api");
        assert_eq!(info.username, "bigsis");
        assert_eq!(info.premium, Some(true));
        assert_eq!(info.register_date.as_deref(), Some("2024-01-10 12:00:00"));
        assert_eq!(info.days_left, Some(1094));
        assert_eq!(info.credits.as_deref(), Some("10.00"));
        assert_eq!(info.sessions.len(), 1);
        assert_eq!(info.sessions[0].device_name, "Default");
        assert_eq!(info.sessions[0].server_location, "Alblasserdam, Netherlands");
        assert_eq!(info.sessions[0].bytes_in, 115000000);
        assert_eq!(info.sessions[0].bytes_out, 32100000);

        let err = parse_web_userinfo_json(r#"{"result":"error","error":"Invalid key"}"#);
        assert_eq!(err.unwrap_err(), "Invalid key");
    }

    #[test]
    fn formats_bytes_human_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }
}
