use crate::split_ipc::{HelperStatus, SplitMode};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::IpAddr;
use std::process::Command;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HealthLevel {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthItem {
    pub level: HealthLevel,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthSummary {
    pub bluetit: HealthItem,
    pub helper: HealthItem,
    pub dbus_group: HealthItem,
}

/// Evaluate whether the current process (or user in `/etc/group`) has the `airvpn` group.
pub fn parse_airvpn_group_check(etc_group: &str, proc_status: &str, username: &str) -> HealthItem {
    let mut airvpn_gid: Option<&str> = None;
    let mut airvpn_members: Vec<&str> = Vec::new();

    for line in etc_group.lines() {
        let mut parts = line.split(':');
        if parts.next() == Some("airvpn") {
            let _passwd = parts.next();
            airvpn_gid = parts.next().filter(|s| !s.is_empty());
            if let Some(m) = parts.next() {
                airvpn_members = m
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            break;
        }
    }

    let Some(gid) = airvpn_gid else {
        return HealthItem {
            level: HealthLevel::Error,
            detail: "Missing 'airvpn' group".into(),
        };
    };

    let active_in_proc = proc_status.lines().any(|line| {
        if let Some(rest) = line.strip_prefix("Groups:") {
            rest.split_whitespace().any(|g| g == gid)
        } else {
            false
        }
    });

    if active_in_proc {
        return HealthItem {
            level: HealthLevel::Ok,
            detail: "OK".into(),
        };
    }

    if !username.is_empty() && airvpn_members.contains(&username) {
        return HealthItem {
            level: HealthLevel::Warn,
            detail: "Log out & back in to apply group".into(),
        };
    }

    HealthItem {
        level: HealthLevel::Error,
        detail: "Add user to 'airvpn' group".into(),
    }
}

fn check_bluetit_service() -> HealthItem {
    let active = Command::new("systemctl")
        .args(["is-active", "bluetit.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    if active == "active" {
        return HealthItem {
            level: HealthLevel::Ok,
            detail: "Running".into(),
        };
    }

    let load_state = Command::new("systemctl")
        .args(["show", "-p", "LoadState", "--value", "bluetit.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    if load_state == "not-found" {
        HealthItem {
            level: HealthLevel::Error,
            detail: "Not installed".into(),
        }
    } else {
        HealthItem {
            level: HealthLevel::Error,
            detail: "Stopped".into(),
        }
    }
}

fn check_helper_health(helper: Option<&HelperStatus>) -> HealthItem {
    match helper {
        Some(h) => {
            let mode = match h.split_mode {
                SplitMode::Include => "Include",
                SplitMode::Exclude => "Exclude",
            };
            let detail = if h.routing_active {
                format!("Running · {mode} · routing active")
            } else {
                format!("Running · {mode}")
            };
            HealthItem {
                level: HealthLevel::Ok,
                detail,
            }
        }
        None => HealthItem {
            level: HealthLevel::Error,
            detail: "Stopped".into(),
        },
    }
}

pub fn check_health(helper: Option<&HelperStatus>) -> HealthSummary {
    let bluetit = check_bluetit_service();
    let helper_item = check_helper_health(helper);
    let etc_group = fs::read_to_string("/etc/group").unwrap_or_default();
    let proc_status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let username = std::env::var("USER").unwrap_or_default();
    let dbus_group = parse_airvpn_group_check(&etc_group, &proc_status, &username);

    HealthSummary {
        bluetit,
        helper: helper_item,
        dbus_group,
    }
}

fn is_non_public_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_multicast()
        || v4.is_broadcast()
        || v4.is_unspecified()
        || is_cgnat
}

fn is_non_public_ipv6(v6: std::net::Ipv6Addr) -> bool {
    let seg0 = v6.segments()[0];
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    let is_ula = (seg0 & 0xfe00) == 0xfc00;
    v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || is_link_local || is_ula
}

fn redact_ip_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let is_tok = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == ':';
        if !is_tok(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_tok(chars[i]) {
            i += 1;
        }
        let raw: String = chars[start..i].iter().collect();
        let trimmed_end = raw.trim_end_matches(|c: char| c == '.' || c == ':');
        let suffix = &raw[trimmed_end.len()..];
        let trimmed = trimmed_end.trim_start_matches(':');
        let prefix = &trimmed_end[..trimmed_end.len() - trimmed.len()];

        // Preserve key=value labels when only the value might be an IP (handled by caller).
        let replaced = if let Ok(ip) = trimmed.parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) if !is_non_public_ipv4(v4) => Some("[IP]"),
                IpAddr::V6(v6) if trimmed.contains("::") && !is_non_public_ipv6(v6) => {
                    Some("[IP]")
                }
                IpAddr::V6(v6)
                    if trimmed.matches(':').count() >= 4 && !is_non_public_ipv6(v6) =>
                {
                    Some("[IP]")
                }
                _ => None,
            }
        } else {
            None
        };

        if let Some(rep) = replaced {
            out.push_str(prefix);
            out.push_str(rep);
            out.push_str(suffix);
        } else {
            out.push_str(&raw);
        }
    }
    out
}

fn redact_key_params(line: &str) -> String {
    let mut result = line.to_string();
    let mut search_from = 0;
    while let Some(pos) = result[search_from..].find("key=") {
        let abs = search_from + pos + 4;
        let end = result[abs..]
            .find(|c: char| c.is_whitespace() || c == '&' || c == '"' || c == '\'' || c == ',')
            .map(|rel| abs + rel)
            .unwrap_or(result.len());
        if end > abs {
            result.replace_range(abs..end, "[REDACTED]");
            search_from = abs + "[REDACTED]".len();
        } else {
            search_from = abs;
        }
    }
    result
}

/// Redact credentials, API keys, usernames, and public IP addresses from diagnostic output.
pub fn redact_diagnostics(text: &str, username: &str, password: &str, api_key: &str) -> String {
    let mut lines_out = Vec::new();
    for raw_line in text.lines() {
        let lower = raw_line.trim_start().to_lowercase();
        if lower.starts_with("air-password ") || lower.starts_with("air-password=") {
            lines_out.push("air-password [REDACTED]".to_string());
            continue;
        }
        if lower.starts_with("air-user ") || lower.starts_with("air-user=") {
            lines_out.push("air-user [USER]".to_string());
            continue;
        }

        let mut line = raw_line.to_string();
        if !password.is_empty() {
            line = line.replace(password, "[REDACTED]");
        }
        if !api_key.is_empty() {
            line = line.replace(api_key, "[REDACTED]");
        }
        if username.len() >= 3 {
            line = line.replace(username, "[USER]");
        }
        line = redact_key_params(&line);
        line = redact_ip_tokens(&line);
        lines_out.push(line);
    }
    lines_out.join("\n")
}

fn read_os_pretty_name() -> String {
    fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_string())
        })
        .unwrap_or_else(|| "Linux".into())
}

fn run_cmd_trimmed(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Build a complete, redacted diagnostic report suitable for pasting into a bug report.
pub fn collect_diagnostic_report(
    version: &str,
    helper: Option<&HelperStatus>,
    tab_proxy_active: bool,
    vpn_summary: &str,
    username: &str,
    password: &str,
    api_key: &str,
) -> String {
    let os_name = read_os_pretty_name();
    let kernel = run_cmd_trimmed("uname", &["-r"]);
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into());
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let health = check_health(helper);
    let tun_state = if fs::metadata("/sys/class/net/tun0").is_ok() {
        "present"
    } else {
        "absent"
    };

    let mut report = String::new();
    report.push_str(&format!("=== AirDeck Diagnostics (v{version}) ===\n"));
    report.push_str(&format!("OS: {os_name}\n"));
    report.push_str(&format!("Kernel: {kernel}\n"));
    report.push_str(&format!("Desktop: {desktop} ({session})\n\n"));

    report.push_str("--- Health ---\n");
    report.push_str(&format!(
        "Bluetit: {} ({:?})\n",
        health.bluetit.detail, health.bluetit.level
    ));
    report.push_str(&format!(
        "Split helper: {} ({:?})\n",
        health.helper.detail, health.helper.level
    ));
    report.push_str(&format!(
        "D-Bus / airvpn group: {} ({:?})\n\n",
        health.dbus_group.detail, health.dbus_group.level
    ));

    report.push_str("--- State ---\n");
    report.push_str(&format!("VPN: {vpn_summary}\n"));
    report.push_str(&format!("tun0: {tun_state}\n"));
    if let Some(h) = helper {
        report.push_str(&format!("Split mode: {:?}\n", h.split_mode));
        report.push_str(&format!("Kill switch: {}\n", h.kill_switch));
        report.push_str(&format!("Routing active: {}\n", h.routing_active));
        report.push_str(&format!("Rules count: {}\n", h.rules.len()));
        report.push_str(&format!("Selected PIDs: {}\n", h.bypassed_pids));
        report.push_str(&format!(
            "WAN interface: {}\n",
            h.wan_interface.as_deref().unwrap_or("none")
        ));
    } else {
        report.push_str("Helper: unavailable\n");
    }
    report.push_str(&format!("Tab SOCKS5 proxy: {tab_proxy_active}\n\n"));

    report.push_str("--- Recent logs (filtered) ---\n");
    let logs = run_cmd_trimmed(
        "journalctl",
        &[
            "-u",
            "bluetit",
            "-u",
            "airdeck-helper",
            "-n",
            "120",
            "--no-pager",
        ],
    );
    let filtered: Vec<&str> = logs
        .lines()
        .filter(|l| !l.contains("Requested method \""))
        .collect();
    let start = filtered.len().saturating_sub(30);
    if filtered.is_empty() {
        report.push_str("(no recent journal entries)\n");
    } else {
        for line in &filtered[start..] {
            report.push_str(line);
            report.push('\n');
        }
    }

    redact_diagnostics(&report, username, password, api_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_airvpn_group_check_all_states() {
        let etc_with_member = "wheel:x:998:alice\nairvpn:x:1001:alice\n";
        let proc_with_gid = "Uid:\t1000\t1000\nGroups:\t998 1000 1001 \n";
        let proc_without_gid = "Uid:\t1000\t1000\nGroups:\t998 1000 \n";

        let ok = parse_airvpn_group_check(etc_with_member, proc_with_gid, "alice");
        assert_eq!(ok.level, HealthLevel::Ok);
        assert_eq!(ok.detail, "OK");

        let warn = parse_airvpn_group_check(etc_with_member, proc_without_gid, "alice");
        assert_eq!(warn.level, HealthLevel::Warn);
        assert!(warn.detail.contains("Log out"));

        let err = parse_airvpn_group_check(
            "wheel:x:998:alice\nairvpn:x:1001:bob\n",
            proc_without_gid,
            "alice",
        );
        assert_eq!(err.level, HealthLevel::Error);
        assert!(err.detail.contains("airvpn"));
    }

    #[test]
    fn redacts_secrets_and_public_ips_while_preserving_private_and_versions() {
        let input = "\
AirDeck v0.1.0 Qt 6.12.1
user alice logged in with s3cr3tPass! and apiKey12345
GET https://airvpn.org/api/userinfo/?format=json&key=deadbeef9999
air-user alice
air-password anotherpass
Server endpoint 134.19.178.166 and v6 2001:db8:85a3::8a2e:370:7334
Local 192.168.1.25 loopback 127.0.0.1 DNS 10.128.0.1 Tailscale 100.100.229.122
Link-local fe80::1 ULA fd7d:76ee:e68f:a993::1 Loopback6 ::1
";
        let out = redact_diagnostics(input, "alice", "s3cr3tPass!", "apiKey12345");
        assert!(!out.contains("s3cr3tPass!"));
        assert!(!out.contains("apiKey12345"));
        assert!(!out.contains("deadbeef9999"));
        assert!(!out.contains("anotherpass"));
        assert!(!out.contains("alice"));
        assert!(!out.contains("134.19.178.166"));
        assert!(!out.contains("2001:db8:85a3::8a2e:370:7334"));

        assert!(out.contains("v0.1.0"));
        assert!(out.contains("6.12.1"));
        assert!(out.contains("[REDACTED]"));
        assert!(out.contains("[USER]"));
        assert!(out.contains("[IP]"));
        assert!(out.contains("192.168.1.25"));
        assert!(out.contains("127.0.0.1"));
        assert!(out.contains("10.128.0.1"));
        assert!(out.contains("100.100.229.122"));
        assert!(out.contains("fe80::1"));
        assert!(out.contains("fd7d:76ee:e68f:a993::1"));
        assert!(out.contains("::1"));
    }
}
