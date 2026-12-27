use airdeck_core::split_ipc::{
    BypassRule, HELPER_SOCKET_PATH, HelperRequest, HelperResponse, HelperStatus,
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
}

struct DaemonState {
    rules: Vec<BypassRule>,
    kill_switch: bool,
    allowed_vpn_ips: Vec<String>,
    routing_active: bool,
    wan_interface: Option<String>,
    bypassed_pids: usize,
}

impl DaemonState {
    fn load() -> Self {
        let (rules, kill_switch) = fs::read_to_string(RULES_FILE)
            .ok()
            .and_then(|s| {
                if let Ok(cfg) = serde_json::from_str::<PersistedConfig>(&s) {
                    Some((cfg.rules, cfg.kill_switch))
                } else {
                    serde_json::from_str::<Vec<BypassRule>>(&s)
                        .ok()
                        .map(|r| (r, false))
                }
            })
            .unwrap_or_default();
        Self {
            rules,
            kill_switch,
            allowed_vpn_ips: Vec::new(),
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

fn sync_network_rules(has_rules: bool) -> (bool, Option<String>) {
    let Some((wan_if, wan_gw)) = detect_wan_gateway() else {
        return (false, None);
    };

    if !has_rules {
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
    //    - Mark non-loopback, non-AirVPN-DNS IPv4 packets with 0x616972 so they route out `wan_if`.
    //      (Exempting 10.128.0.0/16 allows /etc/resolv.conf -> 10.128.0.1 pushed DNS to still resolve!)
    //    - Reject non-DNS IPv6 packets from bypassed apps (`reject`) so dual-stack browsers
    //      immediately fall back via Happy Eyeballs (<1ms) to IPv4 WAN instead of leaking over tun0 IPv6!
    //    - Masquerade marked packets leaving `wan_if` so sockets initially bound to tun0's IP get WAN source IP.
    let nft_script = format!(
        "table inet airdeck_split
delete table inet airdeck_split
table inet airdeck_split {{
    chain output_route {{
        type route hook output priority mangle; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" meta l4proto {{ tcp, udp }} ip daddr != {{ 127.0.0.0/8, 10.128.0.0/16 }} meta mark set {FWMARK_HEX}
    }}
    chain output_filter {{
        type filter hook output priority -10; policy accept;
        socket cgroupv2 level 1 \"airdeck-bypass\" ip6 daddr != {{ ::1, fd7d:76ee:e68f:a993::1, fe80::/10 }} reject
    }}
    chain postrouting {{
        type nat hook postrouting priority srcnat; policy accept;
        meta mark {FWMARK_HEX} oifname \"{wan_if}\" masquerade
    }}
}}
"
    );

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

fn sync_kill_switch(enabled: bool, extra_ips: &[String]) {
    if !enabled {
        let _ = Command::new("nft")
            .args(["delete", "table", "inet", "airdeck_killswitch"])
            .output();
        return;
    }

    let mut v4_eps: Vec<String> = Vec::new();
    let mut v6_eps: Vec<String> = Vec::new();
    for raw in extra_ips
        .iter()
        .cloned()
        .chain(detect_active_wg_endpoints())
    {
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

    let nft_script = format!(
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
    );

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

fn reconcile(state: &mut DaemonState, flush_changed_sockets: bool) {
    let (active, wan) = sync_network_rules(!state.rules.is_empty());
    let (count, changed) = sync_processes(&state.rules);
    if flush_changed_sockets && !changed.is_empty() {
        close_stale_sockets_for_pids(&changed);
    }
    sync_kill_switch(state.kill_switch, &state.allowed_vpn_ips);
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
                    sync_kill_switch(st.kill_switch, &st.allowed_vpn_ips);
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
                    sync_kill_switch(true, &st.allowed_vpn_ips);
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
