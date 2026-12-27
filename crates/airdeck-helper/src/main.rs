use airdeck_core::split_ipc::{
    BypassRule, HELPER_SOCKET_PATH, HelperRequest, HelperResponse, HelperStatus, SplitMode,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;

const RULES_FILE: &str = "/etc/airdeck/split-tunnel.json";
const CGROUP_BYPASS: &str = "/sys/fs/cgroup/airdeck-bypass";
const CGROUP_DEFAULT: &str = "/sys/fs/cgroup/airdeck-default";
const FWMARK_HEX: &str = "0x616972";
const ROUTE_TABLE: &str = "51820";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedConfig {
    #[serde(default)]
    rules: Vec<BypassRule>,
    #[serde(default)]
    kill_switch: bool,
    #[serde(default)]
    split_mode: SplitMode,
}

struct DaemonState {
    rules: Vec<BypassRule>,
    kill_switch: bool,
    split_mode: SplitMode,
    allowed_vpn_ips: Vec<String>,
    last_tun_ips: HashSet<IpAddr>,
    routing_active: bool,
    wan_interface: Option<String>,
    bypassed_pids: usize,
}

impl DaemonState {
    fn load() -> Self {
        let (rules, kill_switch, split_mode) = fs::read_to_string(RULES_FILE)
            .ok()
            .and_then(|s| {
                if let Ok(cfg) = serde_json::from_str::<PersistedConfig>(&s) {
                    Some((cfg.rules, cfg.kill_switch, cfg.split_mode))
                } else {
                    serde_json::from_str::<Vec<BypassRule>>(&s)
                        .ok()
                        .map(|r| (r, false, SplitMode::Exclude))
                }
            })
            .unwrap_or_default();
        Self {
            rules,
            kill_switch,
            split_mode,
            allowed_vpn_ips: Vec::new(),
            last_tun_ips: read_interface_ips("tun0"),
            routing_active: false,
            wan_interface: None,
            bypassed_pids: 0,
        }
    }

    fn save_config(&self) -> Result<(), String> {
        if let Some(parent) = Path::new(RULES_FILE).parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let cfg = PersistedConfig {
            rules: self.rules.clone(),
            kill_switch: self.kill_switch,
            split_mode: self.split_mode,
        };
        let body = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
        fs::write(RULES_FILE, body).map_err(|e| e.to_string())
    }

    fn to_status(&self) -> HelperStatus {
        HelperStatus {
            routing_active: self.routing_active,
            wan_interface: self.wan_interface.clone(),
            bypassed_pids: self.bypassed_pids,
            kill_switch: self.kill_switch,
            split_mode: self.split_mode,
            rules: self.rules.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct ProcInfo {
    ppid: u32,
    uid: u32,
    exe_lower: String,
    cmdline_lower: String,
}

fn ensure_cgroups() -> Result<(), String> {
    fs::create_dir_all(CGROUP_BYPASS)
        .map_err(|e| format!("Failed to create {CGROUP_BYPASS}: {e}"))?;
    fs::create_dir_all(CGROUP_DEFAULT)
        .map_err(|e| format!("Failed to create {CGROUP_DEFAULT}: {e}"))?;
    Ok(())
}

/// Detect physical WAN interface and IPv4 gateway (skipping VPN/bridge virtual interfaces).
fn detect_wan_gateway() -> Option<(String, String)> {
    let out = Command::new("ip")
        .args(["-4", "route", "show", "default"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut gw = None;
        let mut dev = None;
        let mut i = 0;
        while i < tokens.len() {
            if tokens[i] == "via" && i + 1 < tokens.len() {
                gw = Some(tokens[i + 1]);
                i += 2;
            } else if tokens[i] == "dev" && i + 1 < tokens.len() {
                dev = Some(tokens[i + 1]);
                i += 2;
            } else {
                i += 1;
            }
        }
        if let (Some(g), Some(d)) = (gw, dev) {
            if !d.starts_with("tun")
                && !d.starts_with("wg")
                && !d.starts_with("tailscale")
                && !d.starts_with("virbr")
                && !d.starts_with("docker")
                && d != "lo"
            {
                return Some((d.to_string(), g.to_string()));
            }
        }
    }
    None
}

/// Clean up any duplicate `0x00616972` rules inserted into Bluetit's `ip filter OUTPUT` chain
/// and ensure exactly one accept rule exists.
fn sync_bluetit_filter_accept(enable: bool) {
    let Ok(out) = Command::new("nft")
        .args(["-a", "list", "chain", "ip", "filter", "OUTPUT"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let mut handles: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.contains("616972") {
            if let Some(h) = line.rsplit("# handle ").next() {
                let h_trim = h.trim();
                if h_trim.chars().all(|c| c.is_ascii_digit()) {
                    handles.push(h_trim.to_string());
                }
            }
        }
    }

    if !enable {
        for h in handles {
            let _ = Command::new("nft")
                .args(["delete", "rule", "ip", "filter", "OUTPUT", "handle", &h])
                .output();
        }
        return;
    }

    // Keep at most one rule; delete extras if any accumulated previously.
    if handles.len() > 1 {
        for h in &handles[1..] {
            let _ = Command::new("nft")
                .args(["delete", "rule", "ip", "filter", "OUTPUT", "handle", h])
                .output();
        }
    } else if handles.is_empty() {
        let _ = Command::new("nft")
            .args([
                "insert",
                "rule",
                "ip",
                "filter",
                "OUTPUT",
                "meta",
                "mark",
                FWMARK_HEX,
                "accept",
            ])
            .output();
    }
}

fn build_split_nft_script(wan_if: &str, mode: SplitMode) -> String {
    match mode {
        SplitMode::Exclude => format!(
            "table inet airdeck_split
delete table inet airdeck_split
table inet airdeck_split {{
    chain output_route {{
        type route hook output priority mangle; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" meta l4proto {{ tcp, udp, icmp }} ip daddr != {{ 127.0.0.0/8, 10.128.0.0/16, 100.64.0.0/10, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 224.0.0.0/4 }} meta mark set {FWMARK_HEX}
    }}
    chain output_filter {{
        type filter hook output priority -10; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" ip6 daddr != {{ ::1, fd7d:76ee:e68f:a993::1, fe80::/10, fc00::/7, ff00::/8 }} reject
    }}
    chain postrouting {{
        type nat hook postrouting priority srcnat; policy accept;
        meta mark {FWMARK_HEX} oifname \"{wan_if}\" masquerade
    }}
}}
"
        ),
        SplitMode::Include => format!(
            "table inet airdeck_split
delete table inet airdeck_split
table inet airdeck_split {{
    chain output_route {{
        type route hook output priority mangle; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" return
        meta mark & 0x00ff0000 != 0 return
        ip daddr {{ 127.0.0.0/8, 10.128.0.0/16, 100.64.0.0/10, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 224.0.0.0/4 }} return
        meta l4proto {{ tcp, udp, icmp }} meta mark set {FWMARK_HEX}
    }}
    chain output_filter {{
        type filter hook output priority -10; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" return
        ip6 daddr {{ ::1, fd7d:76ee:e68f:a993::1, fe80::/10, fc00::/7, ff00::/8, 2a03:b0c0:0:1010::9b:c001 }} return
        meta l4proto ipv6-icmp return
        reject
    }}
    chain postrouting {{
        type nat hook postrouting priority srcnat; policy accept;
        meta mark {FWMARK_HEX} oifname \"{wan_if}\" masquerade
    }}
}}
"
        ),
    }
}

fn sync_network_rules(mode: SplitMode, has_rules: bool, tun_up: bool) -> (bool, Option<String>) {
    let Some((wan_if, wan_gw)) = detect_wan_gateway() else {
        return (false, None);
    };

    if !(tun_up && (mode == SplitMode::Include || has_rules)) {
        let _ = Command::new("nft")
            .args(["delete", "table", "inet", "airdeck_split"])
            .output();
        sync_bluetit_filter_accept(false);
        return (false, Some(wan_if));
    }

    // 1. Update policy routing table 51820 with physical link subnet + default gateway
    if let Ok(link_routes) = Command::new("ip")
        .args(["-4", "route", "show", "dev", &wan_if, "scope", "link"])
        .output()
    {
        for line in String::from_utf8_lossy(&link_routes.stdout).lines() {
            if let Some(subnet) = line.split_whitespace().next() {
                if subnet.contains('/') {
                    let _ = Command::new("ip")
                        .args([
                            "-4",
                            "route",
                            "replace",
                            subnet,
                            "dev",
                            &wan_if,
                            "table",
                            ROUTE_TABLE,
                        ])
                        .output();
                }
            }
        }
    }

    let _ = Command::new("ip")
        .args([
            "-4",
            "route",
            "replace",
            "default",
            "via",
            &wan_gw,
            "dev",
            &wan_if,
            "table",
            ROUTE_TABLE,
        ])
        .output();

    // 2. Ensure `ip rule` sends fwmark 0x616972 to table 51820
    if let Ok(rules_out) = Command::new("ip").args(["-4", "rule", "show"]).output() {
        let rules_txt = String::from_utf8_lossy(&rules_out.stdout);
        if !rules_txt.contains(ROUTE_TABLE) {
            let _ = Command::new("ip")
                .args([
                    "-4",
                    "rule",
                    "add",
                    "fwmark",
                    FWMARK_HEX,
                    "lookup",
                    ROUTE_TABLE,
                    "priority",
                    "90",
                ])
                .output();
        }
    }

    // 3. Configure nftables cgroupv2 rules:
    //    - Exclude mode: mark selected apps (`airdeck-bypass`) with 0x616972 so they route out `wan_if`.
    //    - Include mode: mark everything except `airdeck-bypass` (and Tailscale fwmark/LAN/DNS) out `wan_if`.
    //    - Reject non-DNS IPv6 packets on WAN-routed traffic so dual-stack apps fall back to IPv4 WAN
    //      instead of leaking over tun0 IPv6.
    //    - Masquerade marked packets leaving `wan_if` so sockets initially bound to tun0's IP get WAN source IP.
    let nft_script = build_split_nft_script(&wan_if, mode);

    if let Ok(mut child) = Command::new("nft")
        .arg("-f")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(nft_script.as_bytes());
        }
        let _ = child.wait();
    }

    // 4. Ensure Bluetit's Kill Switch (`ip filter OUTPUT`) permits marked WAN bypass packets.
    sync_bluetit_filter_accept(true);

    (true, Some(wan_if))
}

fn snapshot_proc_table() -> HashMap<u32, ProcInfo> {
    let mut table = HashMap::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return table;
    };

    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let dir = entry.path();
        let Ok(status) = fs::read_to_string(dir.join("status")) else {
            continue;
        };

        let mut ppid = 0u32;
        let mut uid = 0u32;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("PPid:") {
                ppid = rest.trim().parse::<u32>().unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("Uid:") {
                uid = rest
                    .split_whitespace()
                    .next()
                    .and_then(|u| u.parse::<u32>().ok())
                    .unwrap_or(0);
            }
        }

        let exe_name = fs::read_link(dir.join("exe"))
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
            .or_else(|| {
                fs::read_to_string(dir.join("comm"))
                    .ok()
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_default();

        let cmdline_lower = fs::read(dir.join("cmdline"))
            .ok()
            .map(|bytes| {
                bytes
                    .into_iter()
                    .map(|b| if b == 0 { b' ' } else { b })
                    .collect::<Vec<u8>>()
            })
            .map(|b| String::from_utf8_lossy(&b).to_lowercase())
            .unwrap_or_default();

        table.insert(
            pid,
            ProcInfo {
                ppid,
                uid,
                exe_lower: exe_name.trim_end_matches(" (deleted)").to_lowercase(),
                cmdline_lower,
            },
        );
    }

    table
}

/// Compute the full set of user PIDs matching `rules`, including:
/// - direct binary basename matches (`firefox-esr`, `konqueror`, `steam`, etc.)
/// - all descendant child processes in their process tree (`QtWebEngineProcess`, `Web Content`, etc.)
/// - out-of-tree KDE `kioworker` HTTP helpers referencing `local:/run/user/.../<app_id>`
fn compute_matching_pids(rules: &[BypassRule], procs: &HashMap<u32, ProcInfo>) -> HashSet<u32> {
    let wanted_execs: HashSet<String> = rules
        .iter()
        .flat_map(|r| r.exec_names.iter().map(|e| e.to_lowercase()))
        .collect();
    let wanted_ids: Vec<String> = rules.iter().map(|r| r.app_id.to_lowercase()).collect();

    if wanted_execs.is_empty() {
        return HashSet::new();
    }

    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, info) in procs {
        children_map.entry(info.ppid).or_default().push(pid);
    }

    let mut matched: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<u32> = VecDeque::new();

    for (&pid, info) in procs {
        if info.uid < 1000 {
            continue;
        }
        let direct = wanted_execs.contains(&info.exe_lower);
        let kio_helper = info.exe_lower == "kioworker"
            && wanted_ids
                .iter()
                .any(|id| info.cmdline_lower.contains(&format!("/{id}")));
        let webengine_for_app = info.exe_lower.starts_with("qtwebengine")
            && wanted_ids
                .iter()
                .any(|id| info.cmdline_lower.contains(&format!("application-name={id}")));

        if direct || kio_helper || webengine_for_app {
            if matched.insert(pid) {
                queue.push_back(pid);
            }
        }
    }

    // Include every descendant PID of matched root processes.
    while let Some(parent) = queue.pop_front() {
        if let Some(kids) = children_map.get(&parent) {
            for &kid in kids {
                if matched.insert(kid) {
                    queue.push_back(kid);
                }
            }
        }
    }

    matched
}

fn read_bypass_pids() -> HashSet<u32> {
    fs::read_to_string(format!("{CGROUP_BYPASS}/cgroup.procs"))
        .ok()
        .map(|s| {
            s.lines()
                .filter_map(|l| l.trim().parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Synchronize live running processes (and their child trees) into or out of `airdeck-bypass`.
fn sync_processes(rules: &[BypassRule]) -> (usize, HashSet<u32>) {
    let _ = ensure_cgroups();
    let procs = snapshot_proc_table();
    let target_pids = compute_matching_pids(rules, &procs);
    let current_bypass = read_bypass_pids();

    let mut changed_pids: HashSet<u32> = HashSet::new();

    // Move PIDs no longer bypassed back to `airdeck-default`.
    for &pid in &current_bypass {
        if !target_pids.contains(&pid) {
            if fs::write(format!("{CGROUP_DEFAULT}/cgroup.procs"), format!("{pid}\n")).is_ok() {
                changed_pids.insert(pid);
            }
        }
    }

    // Move newly matched PIDs into `airdeck-bypass`.
    for &pid in &target_pids {
        if !current_bypass.contains(&pid) {
            if fs::write(format!("{CGROUP_BYPASS}/cgroup.procs"), format!("{pid}\n")).is_ok() {
                changed_pids.insert(pid);
            }
        }
    }

    (read_bypass_pids().len(), changed_pids)
}

/// Close existing non-loopback, non-DNS TCP/UDP keep-alive sockets owned by `pids`
/// so refreshing a browser tab immediately establishes a fresh socket on the new route
/// instead of reusing an already-open HTTP/2 or QUIC socket bound to `tun0`.
fn close_stale_sockets_for_pids(pids: &HashSet<u32>) {
    if pids.is_empty() {
        return;
    }
    let Ok(out) = Command::new("ss").args(["-H", "-tupn"]).output() else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);

    for line in text.lines() {
        let belongs = pids
            .iter()
            .any(|pid| line.contains(&format!("pid={pid},")));
        if !belongs {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        // Format: Netid State Recv-Q Send-Q Local_Address:Port Peer_Address:Port Process
        if cols.len() < 6 {
            continue;
        }
        let local = cols[4];
        let peer = cols[5];
        if local.starts_with("127.") || local.starts_with("[::1]") || peer.ends_with(":53") {
            continue;
        }
        if let Some(sport) = local.rsplit(':').next() {
            if sport.chars().all(|c| c.is_ascii_digit()) {
                let _ = Command::new("ss")
                    .args(["-K", "sport", "=", &format!(":{sport}")])
                    .output();
            }
        }
    }
}

fn detect_active_wg_endpoints() -> Vec<String> {
    let mut ips = Vec::new();
    let Ok(out) = Command::new("wg")
        .args(["show", "tun0", "endpoints"])
        .output()
    else {
        return ips;
    };
    if !out.status.success() {
        return ips;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(endpoint) = line.split_whitespace().nth(1) else {
            continue;
        };
        if endpoint == "(none)" {
            continue;
        }
        let host = if endpoint.starts_with('[') {
            endpoint
                .strip_prefix('[')
                .and_then(|s| s.split(']').next())
                .unwrap_or("")
        } else {
            endpoint.rsplit_once(':').map(|(h, _)| h).unwrap_or("")
        };
        if host.parse::<IpAddr>().is_ok() && !ips.iter().any(|x| x == host) {
            ips.push(host.to_string());
        }
    }
    ips
}

fn build_killswitch_nft_script(mode: SplitMode, extra_ips: &[String]) -> String {
    match mode {
        SplitMode::Exclude => {
            let mut v4_eps: Vec<String> = Vec::new();
            let mut v6_eps: Vec<String> = Vec::new();
            for raw in extra_ips {
                match raw.parse::<IpAddr>() {
                    Ok(IpAddr::V4(ip)) => {
                        let s = ip.to_string();
                        if !v4_eps.contains(&s) {
                            v4_eps.push(s);
                        }
                    }
                    Ok(IpAddr::V6(ip)) => {
                        let s = ip.to_string();
                        if !v6_eps.contains(&s) {
                            v6_eps.push(s);
                        }
                    }
                    Err(_) => {}
                }
            }

            let mut extra_rules = String::new();
            if !v4_eps.is_empty() {
                extra_rules.push_str(&format!(
                    "        ip daddr {{ {} }} accept\n",
                    v4_eps.join(", ")
                ));
            }
            if !v6_eps.is_empty() {
                extra_rules.push_str(&format!(
                    "        ip6 daddr {{ {} }} accept\n",
                    v6_eps.join(", ")
                ));
            }

            format!(
                "table inet airdeck_killswitch
delete table inet airdeck_killswitch
table inet airdeck_killswitch {{
    chain output {{
        type filter hook output priority filter - 5; policy drop;
        oifname \"lo\" accept
        oifname \"tun*\" accept
        oifname \"wg*\" accept
        meta mark {FWMARK_HEX} accept
        ip daddr {{ 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255 }} accept
        ip6 daddr {{ fe80::/10, fc00::/7, ff00::/8 }} accept
        meta l4proto ipv6-icmp accept
        ip daddr {{ 63.33.78.166, 54.93.175.114, 82.196.3.205, 63.33.116.50 }} tcp dport {{ 80, 443 }} accept
        ip6 daddr 2a03:b0c0:0:1010::9b:c001 tcp dport {{ 80, 443 }} accept
{extra_rules}        reject
    }}
}}
"
            )
        }
        SplitMode::Include => "table inet airdeck_killswitch
delete table inet airdeck_killswitch
table inet airdeck_killswitch {
    chain output {
        type filter hook output priority filter - 5; policy drop;
        socket cgroupv2 level 1 != \"airdeck-bypass\" accept
        oifname \"lo\" accept
        oifname \"tun*\" accept
        oifname \"wg*\" accept
        ip daddr { 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255 } accept
        ip6 daddr { fe80::/10, fc00::/7, ff00::/8 } accept
        meta l4proto ipv6-icmp accept
        reject
    }
}
"
        .to_string(),
    }
}

fn sync_kill_switch(enabled: bool, mode: SplitMode, extra_ips: &[String]) {
    if !enabled {
        let _ = Command::new("nft")
            .args(["delete", "table", "inet", "airdeck_killswitch"])
            .output();
        return;
    }

    let combined_ips: Vec<String> = extra_ips
        .iter()
        .cloned()
        .chain(detect_active_wg_endpoints())
        .collect();
    let nft_script = build_killswitch_nft_script(mode, &combined_ips);

    if let Ok(mut child) = Command::new("nft")
        .arg("-f")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(nft_script.as_bytes());
        }
        let _ = child.wait();
    }
}

const AIRVPN_BOOTSTRAP_IPS: &[&str] = &[
    "63.33.78.166",
    "54.93.175.114",
    "82.196.3.205",
    "63.33.116.50",
    "2a03:b0c0:0:1010::9b:c001",
];

fn is_link_local_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local() || v4.is_unspecified(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn is_public_routable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_cgnat = a == 100 && (64..=127).contains(&b);
            !v4.is_loopback()
                && !v4.is_private()
                && !v4.is_link_local()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && !v4.is_unspecified()
                && !is_cgnat
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_link_local
                && !is_ula
        }
    }
}

fn parse_interface_ips(output: &str) -> HashSet<IpAddr> {
    let mut ips = HashSet::new();
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut i = 0;
        while i + 1 < tokens.len() {
            if tokens[i] == "inet" || tokens[i] == "inet6" {
                let raw = tokens[i + 1].split('/').next().unwrap_or("");
                if let Ok(ip) = raw.parse::<IpAddr>() {
                    if !is_link_local_or_loopback(ip) {
                        ips.insert(ip);
                    }
                }
                i += 2;
            } else {
                i += 1;
            }
        }
    }
    ips
}

fn read_interface_ips(dev: &str) -> HashSet<IpAddr> {
    let Ok(out) = Command::new("ip")
        .args(["-o", "addr", "show", "dev", dev])
        .output()
    else {
        return HashSet::new();
    };
    if !out.status.success() {
        return HashSet::new();
    }
    parse_interface_ips(&String::from_utf8_lossy(&out.stdout))
}

fn parse_host_port(addr: &str) -> Option<(IpAddr, u16)> {
    let (host_raw, port_str) = addr.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok()?;
    let host_unbracketed = host_raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host_raw);
    let host = host_unbracketed.split('%').next().unwrap_or(host_unbracketed);
    let ip = host.parse::<IpAddr>().ok()?;
    Some((ip, port))
}

fn fmt_ss_ip(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

fn should_flush_wan_socket(
    local_ip: IpAddr,
    peer_ip: IpAddr,
    users_col: Option<&str>,
    wan_ips: &HashSet<IpAddr>,
    exempt_peers: &HashSet<IpAddr>,
    selected_pids: &HashSet<u32>,
    mode: SplitMode,
) -> bool {
    if !wan_ips.contains(&local_ip) {
        return false;
    }
    if !is_public_routable_ip(peer_ip) || exempt_peers.contains(&peer_ip) {
        return false;
    }
    let Some(users) = users_col else {
        // Leave kernel sockets (e.g. WireGuard tunnel) untouched.
        return false;
    };
    if !users.contains("users:(") {
        return false;
    }
    if users.contains("\"bluetit\"")
        || users.contains("\"tailscaled\"")
        || users.contains("\"openvpn\"")
    {
        return false;
    }
    let in_selected = selected_pids
        .iter()
        .any(|pid| users.contains(&format!("pid={pid},")));
    match mode {
        SplitMode::Exclude => !in_selected,
        SplitMode::Include => in_selected,
    }
}

/// Immediately kill sockets still bound to removed `tun0` IP(s) on disconnect or server switch.
fn flush_sockets_for_src_ips(dead_ips: &[IpAddr]) {
    for ip in dead_ips {
        let _ = Command::new("ss")
            .args(["-K", "src", &fmt_ss_ip(*ip)])
            .output();
    }
}

/// Immediately reset stale established public sockets bound to the physical WAN IP when the VPN
/// comes up, so apps that should use the VPN reconnect over `tun0` instead of hanging on dead flows.
fn flush_stale_wan_sockets(
    wan_if: &str,
    exempt_peers: &HashSet<IpAddr>,
    selected_pids: &HashSet<u32>,
    mode: SplitMode,
) {
    let wan_ips = read_interface_ips(wan_if);
    if wan_ips.is_empty() {
        return;
    }
    let Ok(out) = Command::new("ss")
        .args(["-H", "-tupn", "state", "established"])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let Some((local_ip, local_port)) = parse_host_port(cols[4]) else {
            continue;
        };
        let Some((peer_ip, peer_port)) = parse_host_port(cols[5]) else {
            continue;
        };
        if !should_flush_wan_socket(
            local_ip,
            peer_ip,
            cols.get(6).copied(),
            &wan_ips,
            exempt_peers,
            selected_pids,
            mode,
        ) {
            continue;
        }
        let _ = Command::new("ss")
            .args([
                "-K",
                "src",
                &fmt_ss_ip(local_ip),
                "sport",
                "=",
                &format!(":{local_port}"),
                "dst",
                &fmt_ss_ip(peer_ip),
                "dport",
                "=",
                &format!(":{peer_port}"),
            ])
            .output();
    }
}

/// Immediately kill stale `tun0` sockets for non-selected apps when switching to Include mode
/// so they seamlessly re-establish over the normal WAN connection.
fn flush_stale_tun_sockets_for_unselected(
    tun_ips: &HashSet<IpAddr>,
    exempt_peers: &HashSet<IpAddr>,
    selected_pids: &HashSet<u32>,
) {
    if tun_ips.is_empty() {
        return;
    }
    let Ok(out) = Command::new("ss")
        .args(["-H", "-tupn", "state", "established"])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let Some((local_ip, local_port)) = parse_host_port(cols[4]) else {
            continue;
        };
        let Some((peer_ip, peer_port)) = parse_host_port(cols[5]) else {
            continue;
        };
        if !should_flush_wan_socket(
            local_ip,
            peer_ip,
            cols.get(6).copied(),
            tun_ips,
            exempt_peers,
            selected_pids,
            SplitMode::Exclude,
        ) {
            continue;
        }
        let _ = Command::new("ss")
            .args([
                "-K",
                "src",
                &fmt_ss_ip(local_ip),
                "sport",
                "=",
                &format!(":{local_port}"),
                "dst",
                &fmt_ss_ip(peer_ip),
                "dport",
                "=",
                &format!(":{peer_port}"),
            ])
            .output();
    }
}

fn collect_exempt_peers(allowed_vpn_ips: &[String]) -> HashSet<IpAddr> {
    let mut exempt_peers: HashSet<IpAddr> = HashSet::new();
    for raw in AIRVPN_BOOTSTRAP_IPS
        .iter()
        .copied()
        .chain(allowed_vpn_ips.iter().map(String::as_str))
        .chain(detect_active_wg_endpoints().iter().map(String::as_str))
    {
        if let Ok(ip) = raw.parse::<IpAddr>() {
            exempt_peers.insert(ip);
        }
    }
    exempt_peers
}

fn reconcile(state: &mut DaemonState, flush_changed_sockets: bool) {
    let current_tun_ips = read_interface_ips("tun0");
    let tun_up = !current_tun_ips.is_empty();
    let (active, wan) = sync_network_rules(state.split_mode, !state.rules.is_empty(), tun_up);
    let (count, changed) = sync_processes(&state.rules);
    if flush_changed_sockets && !changed.is_empty() {
        close_stale_sockets_for_pids(&changed);
    }

    let dead_tun_ips: Vec<IpAddr> = state
        .last_tun_ips
        .difference(&current_tun_ips)
        .copied()
        .collect();
    if !dead_tun_ips.is_empty() {
        flush_sockets_for_src_ips(&dead_tun_ips);
    }
    if state.last_tun_ips.is_empty() && tun_up {
        let exempt_peers = collect_exempt_peers(&state.allowed_vpn_ips);
        if let Some(ref wan_if) = wan {
            flush_stale_wan_sockets(wan_if, &exempt_peers, &read_bypass_pids(), state.split_mode);
        }
    }
    state.last_tun_ips = current_tun_ips;

    sync_kill_switch(state.kill_switch, state.split_mode, &state.allowed_vpn_ips);
    state.bypassed_pids = count;
    state.routing_active = active;
    state.wan_interface = wan;
}

fn is_authorized_peer(stream: &UnixStream) -> bool {
    let Ok(cred) = stream.peer_cred() else {
        return false;
    };
    let uid = cred.uid();
    if uid == 0 {
        return true;
    }
    if let Ok(out) = Command::new("id").args(["-Gn", &uid.to_string()]).output() {
        let groups = String::from_utf8_lossy(&out.stdout);
        return groups
            .split_whitespace()
            .any(|g| g == "airvpn" || g == "wheel" || g == "sudo");
    }
    false
}

async fn handle_client(stream: UnixStream, state: Arc<Mutex<DaemonState>>) {
    if !is_authorized_peer(&stream) {
        let resp = HelperResponse::Error {
            message: "Permission denied: user must be in airvpn, wheel, or sudo group".into(),
        };
        if let Ok(mut s) = serde_json::to_string(&resp) {
            s.push('\n');
            let mut stream = stream;
            let _ = stream.write_all(s.as_bytes()).await;
        }
        return;
    }

    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    while let Ok(Some(line)) = lines.next_line().await {
        let resp = match serde_json::from_str::<HelperRequest>(&line) {
            Ok(HelperRequest::Status) | Ok(HelperRequest::RefreshNow) => {
                let mut st = state.lock().await;
                reconcile(&mut st, false);
                HelperResponse::Ok {
                    data: st.to_status(),
                }
            }
            Ok(HelperRequest::SetBypass {
                app_id,
                display_name,
                exec_names,
                enabled,
            }) => {
                let mut st = state.lock().await;
                st.rules.retain(|r| !r.app_id.eq_ignore_ascii_case(&app_id));
                if enabled {
                    st.rules.push(BypassRule {
                        app_id,
                        display_name,
                        exec_names,
                    });
                    st.rules.sort_by(|a, b| a.display_name.cmp(&b.display_name));
                }
                if let Err(e) = st.save_config() {
                    HelperResponse::Error { message: e }
                } else {
                    // Flush stale keep-alive sockets immediately when user toggles an app!
                    reconcile(&mut st, true);
                    HelperResponse::Ok {
                        data: st.to_status(),
                    }
                }
            }
            Ok(HelperRequest::SetKillSwitch { enabled }) => {
                let mut st = state.lock().await;
                st.kill_switch = enabled;
                if let Err(e) = st.save_config() {
                    HelperResponse::Error { message: e }
                } else {
                    sync_kill_switch(st.kill_switch, st.split_mode, &st.allowed_vpn_ips);
                    HelperResponse::Ok {
                        data: st.to_status(),
                    }
                }
            }
            Ok(HelperRequest::SetSplitMode { mode }) => {
                let mut st = state.lock().await;
                let changed = st.split_mode != mode;
                st.split_mode = mode;
                if let Err(e) = st.save_config() {
                    HelperResponse::Error { message: e }
                } else {
                    reconcile(&mut st, true);
                    if changed && !st.last_tun_ips.is_empty() {
                        let exempt_peers = collect_exempt_peers(&st.allowed_vpn_ips);
                        let selected = read_bypass_pids();
                        if let Some(ref wan_if) = st.wan_interface {
                            flush_stale_wan_sockets(wan_if, &exempt_peers, &selected, mode);
                        }
                        if mode == SplitMode::Include {
                            flush_stale_tun_sockets_for_unselected(
                                &st.last_tun_ips,
                                &exempt_peers,
                                &selected,
                            );
                        }
                    }
                    HelperResponse::Ok {
                        data: st.to_status(),
                    }
                }
            }
            Ok(HelperRequest::SetVpnEndpoints { ips }) => {
                let mut st = state.lock().await;
                st.allowed_vpn_ips = ips
                    .into_iter()
                    .filter(|s| s.parse::<IpAddr>().is_ok())
                    .collect();
                if st.kill_switch {
                    sync_kill_switch(true, st.split_mode, &st.allowed_vpn_ips);
                }
                HelperResponse::Ok {
                    data: st.to_status(),
                }
            }
            Err(e) => HelperResponse::Error {
                message: format!("Invalid request: {e}"),
            },
        };

        if let Ok(mut payload) = serde_json::to_string(&resp) {
            payload.push('\n');
            if writer.write_all(payload.as_bytes()).await.is_err() {
                break;
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    ensure_cgroups().map_err(std::io::Error::other)?;

    let sock_path = Path::new(HELPER_SOCKET_PATH);
    if let Some(parent) = sock_path.parent() {
        fs::create_dir_all(parent)?;
    }
    if sock_path.exists() {
        let _ = fs::remove_file(sock_path);
    }

    let listener = UnixListener::bind(sock_path)?;
    fs::set_permissions(sock_path, fs::Permissions::from_mode(0o666))?;

    let state = Arc::new(Mutex::new(DaemonState::load()));
    {
        let mut st = state.lock().await;
        reconcile(&mut st, true);
    }

    let bg_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let mut st = bg_state.lock().await;
            // Flush VPN-bound sockets if a newly spawned child/helper process (like kioworker) just joined!
            reconcile(&mut st, false);
        }
    });

    println!("airdeck-helper listening on {HELPER_SOCKET_PATH}");

    loop {
        let (stream, _) = listener.accept().await?;
        let st = state.clone();
        tokio::spawn(async move {
            handle_client(stream, st).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_interface_ips_skips_loopback_and_link_local() {
        let sample = "\
1: lo    inet 127.0.0.1/8 scope host lo
1: lo    inet6 ::1/128 scope host
2: enp34s0    inet 192.168.0.140/24 brd 192.168.0.255 scope global dynamic noprefixroute enp34s0
2: enp34s0    inet6 2a06:5902:59c0:4b00::1/64 scope global dynamic noprefixroute
2: enp34s0    inet6 fe80::91b2:d0f2:5a51:c76c/64 scope link noprefixroute
";
        let ips = parse_interface_ips(sample);
        assert!(ips.contains(&"192.168.0.140".parse::<IpAddr>().unwrap()));
        assert!(ips.contains(&"2a06:5902:59c0:4b00::1".parse::<IpAddr>().unwrap()));
        assert!(!ips.contains(&"127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(!ips.contains(&"::1".parse::<IpAddr>().unwrap()));
        assert!(!ips.contains(&"fe80::91b2:d0f2:5a51:c76c".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn parses_host_port_variants() {
        assert_eq!(
            parse_host_port("192.168.0.140:443"),
            Some(("192.168.0.140".parse().unwrap(), 443))
        );
        assert_eq!(
            parse_host_port("[2a06:5902:59c0:4b00::1]:8443"),
            Some(("2a06:5902:59c0:4b00::1".parse().unwrap(), 8443))
        );
        assert_eq!(
            parse_host_port("[fe80::1%enp34s0]:53"),
            Some(("fe80::1".parse().unwrap(), 53))
        );
        assert_eq!(parse_host_port("invalid"), None);
    }

    #[test]
    fn classifies_public_vs_non_public_ips() {
        assert!(is_public_routable_ip("142.250.179.238".parse().unwrap()));
        assert!(is_public_routable_ip("2a00:1450:4009:81f::200e".parse().unwrap()));
        assert!(!is_public_routable_ip("192.168.0.1".parse().unwrap()));
        assert!(!is_public_routable_ip("10.134.47.13".parse().unwrap()));
        assert!(!is_public_routable_ip("100.100.229.122".parse().unwrap()));
        assert!(!is_public_routable_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_routable_ip("fd7d:76ee:e68f:a993::1".parse().unwrap()));
        assert!(!is_public_routable_ip("fe80::1".parse().unwrap()));
    }

    #[test]
    fn should_flush_wan_socket_spares_system_and_bypassed_flows() {
        let wan_ips: HashSet<IpAddr> = ["192.168.0.140".parse().unwrap()].into_iter().collect();
        let exempt: HashSet<IpAddr> = ["85.203.39.162".parse().unwrap()].into_iter().collect();
        let bypass: HashSet<u32> = [4242].into_iter().collect();

        let local = "192.168.0.140".parse().unwrap();
        let pub_peer = "142.250.179.238".parse().unwrap();

        assert!(should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"electron\",pid=1234,fd=25))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        // Bypassed app PID
        assert!(!should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"Discord\",pid=4242,fd=18))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        // Include mode: only selected PIDs are flushed
        assert!(!should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"electron\",pid=1234,fd=25))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Include,
        ));
        assert!(should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"Discord\",pid=4242,fd=18))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Include,
        ));
        // Exempt VPN endpoint
        assert!(!should_flush_wan_socket(
            local,
            "85.203.39.162".parse().unwrap(),
            Some("users:((\"electron\",pid=1234,fd=25))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        // LAN / Tailscale peers
        assert!(!should_flush_wan_socket(
            local,
            "192.168.0.1".parse().unwrap(),
            Some("users:((\"firefox\",pid=1234,fd=25))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        assert!(!should_flush_wan_socket(
            local,
            "100.100.229.122".parse().unwrap(),
            Some("users:((\"ssh\",pid=1234,fd=25))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        // Protected daemons and kernel sockets
        assert!(!should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"bluetit\",pid=99,fd=9))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        assert!(!should_flush_wan_socket(
            local,
            pub_peer,
            Some("users:((\"tailscaled\",pid=88,fd=7))"),
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
        assert!(!should_flush_wan_socket(
            local,
            pub_peer,
            None,
            &wan_ips,
            &exempt,
            &bypass,
            SplitMode::Exclude,
        ));
    }

    #[test]
    fn builds_split_nft_script_for_both_modes() {
        let exclude = build_split_nft_script("enp34s0", SplitMode::Exclude);
        assert!(exclude.contains("socket cgroupv2 level 1 \"airdeck-bypass\" meta l4proto { tcp, udp, icmp } ip daddr != {"));
        assert!(exclude.contains("100.64.0.0/10"));
        assert!(exclude.contains("meta mark 0x616972 oifname \"enp34s0\" masquerade"));

        let include = build_split_nft_script("enp34s0", SplitMode::Include);
        assert!(include.contains("socket cgroupv2 level 1 \"airdeck-bypass\" return"));
        assert!(include.contains("meta mark & 0x00ff0000 != 0 return"));
        assert!(include.contains("100.64.0.0/10"));
        assert!(include.contains("meta l4proto { tcp, udp, icmp } meta mark set 0x616972"));
        assert!(include.contains("2a03:b0c0:0:1010::9b:c001"));
    }

    #[test]
    fn builds_killswitch_nft_script_for_both_modes() {
        let exclude = build_killswitch_nft_script(SplitMode::Exclude, &["85.203.39.162".into()]);
        assert!(exclude.contains("policy drop;"));
        assert!(exclude.contains("meta mark 0x616972 accept"));
        assert!(exclude.contains("85.203.39.162"));
        assert!(!exclude.contains("socket cgroupv2"));

        let include = build_killswitch_nft_script(SplitMode::Include, &["85.203.39.162".into()]);
        assert!(include.contains("policy drop;"));
        assert!(include.contains("socket cgroupv2 level 1 != \"airdeck-bypass\" accept"));
        assert!(include.contains("oifname \"tun*\" accept"));
        assert!(include.contains("reject"));
    }
}
