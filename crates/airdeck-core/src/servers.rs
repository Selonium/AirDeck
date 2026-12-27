use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

pub const AIRVPN_STATUS_URL: &str = "https://airvpn.org/api/status/";

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("Failed to fetch AirVPN server list: {0}")]
    Http(#[from] reqwest::Error),
    #[error("No healthy servers available matching selection")]
    NoServerAvailable,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiResponse {
    #[serde(default)]
    servers: Vec<ApiServer>,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiServer {
    public_name: String,
    country_name: String,
    country_code: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    continent: String,
    #[serde(default)]
    bw: u64,
    #[serde(default)]
    bw_max: u64,
    #[serde(default)]
    users: u32,
    #[serde(default)]
    currentload: u16,
    #[serde(default)]
    ip_v4_in1: String,
    #[serde(default)]
    ip_v4_in2: String,
    #[serde(default)]
    ip_v4_in3: String,
    #[serde(default)]
    ip_v4_in4: String,
    #[serde(default)]
    health: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AirServer {
    pub name: String,
    pub country_name: String,
    pub country_code: String,
    pub city: String,
    pub continent: String,
    pub bw_mbps: u64,
    pub bw_max_mbps: u64,
    pub users: u32,
    pub load_pct: u16,
    pub ipv4: String,
    #[serde(default)]
    pub entry_ipv4s: Vec<String>,
    pub healthy: bool,
    pub ping_ms: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Country,
    Ping,
    Load,
}

#[derive(Debug, Clone)]
pub struct CountrySummary {
    pub country_code: String,
    pub country_name: String,
    pub server_count: usize,
    pub best_ping_ms: Option<u32>,
    pub lowest_load_pct: u16,
    pub avg_load_pct: u16,
    pub best_server_name: String,
}

pub async fn fetch_servers() -> Result<Vec<AirServer>, ServerError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("AirDeck/0.1")
        .build()?;

    let resp: ApiResponse = client.get(AIRVPN_STATUS_URL).send().await?.json().await?;
    let servers = resp
        .servers
        .into_iter()
        .map(|s| {
            let mut entry_ipv4s = Vec::new();
            for ip in [s.ip_v4_in1.as_str(), s.ip_v4_in2.as_str(), s.ip_v4_in3.as_str(), s.ip_v4_in4.as_str()] {
                let ip = ip.trim();
                if !ip.is_empty() && !entry_ipv4s.iter().any(|existing| existing == ip) {
                    entry_ipv4s.push(ip.to_string());
                }
            }
            AirServer {
                name: s.public_name,
                country_name: s.country_name,
                country_code: s.country_code.to_uppercase(),
                city: s.location,
                continent: s.continent,
                bw_mbps: s.bw,
                bw_max_mbps: s.bw_max,
                users: s.users,
                load_pct: s.currentload,
                ipv4: s.ip_v4_in1,
                entry_ipv4s,
                healthy: s.health.eq_ignore_ascii_case("ok"),
                ping_ms: None,
            }
        })
        .collect();

    Ok(servers)
}

pub fn servers_cache_path() -> std::path::PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
        .join("airdeck")
        .join("servers.json")
}

pub fn load_cached_servers() -> Vec<AirServer> {
    std::fs::read_to_string(servers_cache_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<AirServer>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_cached_servers(servers: &[AirServer]) {
    let path = servers_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(body) = serde_json::to_string(servers) {
        let _ = std::fs::write(path, body);
    }
}

/// Measure latency to AirVPN servers concurrently.
/// Probes one representative server per (country, city) via TCP/443 (with ICMP fallback)
/// and applies that latency to servers in the same datacenter city so probing 250+ servers
/// completes in ~1-2 seconds.
pub async fn probe_latencies(mut servers: Vec<AirServer>) -> Vec<AirServer> {
    // Group by (country_code, city) and pick the first healthy server with an IPv4.
    let mut city_targets: HashMap<(String, String), String> = HashMap::new();
    for s in &servers {
        if s.healthy && !s.ipv4.is_empty() {
            city_targets
                .entry((s.country_code.clone(), s.city.clone()))
                .or_insert_with(|| s.ipv4.clone());
        }
    }

    let sem = Arc::new(Semaphore::new(24));
    let mut handles = Vec::with_capacity(city_targets.len());

    for (key, ip) in city_targets {
        let sem = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.ok();
            let ping = measure_ip_latency(&ip).await;
            (key, ping)
        }));
    }

    let mut city_pings: HashMap<(String, String), Option<u32>> = HashMap::new();
    for h in handles {
        if let Ok((key, ping)) = h.await {
            city_pings.insert(key, ping);
        }
    }

    for s in &mut servers {
        if let Some(ping) = city_pings.get(&(s.country_code.clone(), s.city.clone())) {
            s.ping_ms = *ping;
        }
    }

    servers
}

async fn measure_ip_latency(ip: &str) -> Option<u32> {
    // Try TCP connect to port 443 (AirVPN OpenVPN/TLS entry) first—works unprivileged everywhere.
    if let Ok(addr) = format!("{ip}:443").parse::<SocketAddr>() {
        let start = Instant::now();
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_millis(900), TcpStream::connect(addr)).await {
            return Some(start.elapsed().as_millis().max(1) as u32);
        }
    }

    // Fallback to single ICMP ping via system `ping`.
    let out = tokio::process::Command::new("ping")
        .args(["-c", "1", "-W", "1", ip])
        .output()
        .await
        .ok()?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        for token in text.split_whitespace() {
            if let Some(val) = token.strip_prefix("time=") {
                if let Ok(ms) = val.parse::<f64>() {
                    return Some(ms.round().max(1.0) as u32);
                }
            }
        }
    }
    None
}

/// Smart Auto-Select:
/// - With `desired_country`: choose the healthy server with the **lowest load** in that country
///   (tie-break: lowest ping, highest bandwidth).
/// - Without `desired_country`: choose the **lowest ping country**, and within that country
///   choose the healthy server with the **lowest load**.
pub fn select_best_server<'a>(
    servers: &'a [AirServer],
    desired_country: Option<&str>,
) -> Result<&'a AirServer, ServerError> {
    let healthy: Vec<&AirServer> = servers.iter().filter(|s| s.healthy).collect();
    if healthy.is_empty() {
        return Err(ServerError::NoServerAvailable);
    }

    if let Some(cc) = desired_country {
        let cc_upper = cc.trim().to_uppercase();
        let in_country: Vec<&AirServer> = healthy
            .into_iter()
            .filter(|s| {
                s.country_code.eq_ignore_ascii_case(&cc_upper)
                    || s.country_name.eq_ignore_ascii_case(cc.trim())
            })
            .collect();

        return in_country
            .into_iter()
            .min_by_key(|s| (s.load_pct, s.ping_ms.unwrap_or(u32::MAX), std::cmp::Reverse(s.bw_max_mbps)))
            .ok_or(ServerError::NoServerAvailable);
    }

    // No desired country: find lowest ping country first.
    let mut by_country: HashMap<&str, Vec<&AirServer>> = HashMap::new();
    for s in &healthy {
        by_country.entry(s.country_code.as_str()).or_default().push(*s);
    }

    let best_country = by_country
        .into_iter()
        .min_by_key(|(_, list)| {
            let best_ping = list
                .iter()
                .filter_map(|s| s.ping_ms)
                .min()
                .unwrap_or(u32::MAX);
            let min_load = list.iter().map(|s| s.load_pct).min().unwrap_or(u16::MAX);
            (best_ping, min_load)
        })
        .map(|(_, list)| list)
        .ok_or(ServerError::NoServerAvailable)?;

    // Within the lowest-ping country, pick the lowest load server.
    best_country
        .into_iter()
        .min_by_key(|s| (s.load_pct, s.ping_ms.unwrap_or(u32::MAX), std::cmp::Reverse(s.bw_max_mbps)))
        .ok_or(ServerError::NoServerAvailable)
}

pub fn summarize_countries(servers: &[AirServer]) -> Vec<CountrySummary> {
    let mut map: HashMap<String, Vec<&AirServer>> = HashMap::new();
    for s in servers.iter().filter(|s| s.healthy) {
        map.entry(s.country_code.clone()).or_default().push(s);
    }

    let mut out: Vec<CountrySummary> = map
        .into_iter()
        .filter_map(|(code, list)| {
            let first = list.first()?;
            let best_ping_ms = list.iter().filter_map(|s| s.ping_ms).min();
            let lowest_load_pct = list.iter().map(|s| s.load_pct).min().unwrap_or(100);
            let avg_load_pct = (list.iter().map(|s| s.load_pct as u32).sum::<u32>()
                / list.len().max(1) as u32) as u16;
            let best_server = list
                .iter()
                .min_by_key(|s| (s.load_pct, s.ping_ms.unwrap_or(u32::MAX)))?;
            Some(CountrySummary {
                country_code: code,
                country_name: first.country_name.clone(),
                server_count: list.len(),
                best_ping_ms,
                lowest_load_pct,
                avg_load_pct,
                best_server_name: best_server.name.clone(),
            })
        })
        .collect();

    out.sort_by(|a, b| a.country_name.cmp(&b.country_name));
    out
}

pub fn sort_servers(servers: &mut [AirServer], sort_by: SortBy) {
    match sort_by {
        SortBy::Country => servers.sort_by(|a, b| {
            a.country_name
                .cmp(&b.country_name)
                .then_with(|| a.load_pct.cmp(&b.load_pct))
                .then_with(|| a.name.cmp(&b.name))
        }),
        SortBy::Ping => servers.sort_by(|a, b| {
            a.ping_ms
                .unwrap_or(u32::MAX)
                .cmp(&b.ping_ms.unwrap_or(u32::MAX))
                .then_with(|| a.load_pct.cmp(&b.load_pct))
        }),
        SortBy::Load => servers.sort_by(|a, b| {
            a.load_pct
                .cmp(&b.load_pct)
                .then_with(|| a.ping_ms.unwrap_or(u32::MAX).cmp(&b.ping_ms.unwrap_or(u32::MAX)))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(name: &str, cc: &str, cname: &str, load: u16, ping: Option<u32>, healthy: bool) -> AirServer {
        AirServer {
            name: name.into(),
            country_name: cname.into(),
            country_code: cc.into(),
            city: "City".into(),
            continent: "Europe".into(),
            bw_mbps: 100,
            bw_max_mbps: 10000,
            users: 50,
            load_pct: load,
            ipv4: "1.2.3.4".into(),
            entry_ipv4s: vec!["1.2.3.4".into()],
            healthy,
            ping_ms: ping,
        }
    }

    #[test]
    fn auto_with_country_picks_lowest_load() {
        let servers = vec![
            mk("NL-Busy", "NL", "Netherlands", 65, Some(15), true),
            mk("NL-Quiet", "NL", "Netherlands", 12, Some(19), true),
            mk("NL-Down", "NL", "Netherlands", 1, Some(10), false),
            mk("DE-Quiet", "DE", "Germany", 5, Some(22), true),
        ];
        let best = select_best_server(&servers, Some("NL")).unwrap();
        assert_eq!(best.name, "NL-Quiet");
    }

    #[test]
    fn auto_without_country_picks_lowest_ping_country_then_lowest_load() {
        let servers = vec![
            mk("UK-FastHighLoad", "GB", "United Kingdom", 80, Some(11), true),
            mk("UK-LowLoad", "GB", "United Kingdom", 18, Some(14), true),
            mk("NL-VeryLowLoad", "NL", "Netherlands", 5, Some(20), true),
            mk("US-Empty", "US", "United States", 2, Some(95), true),
        ];
        // Lowest ping country is GB (11ms), and lowest load inside GB is UK-LowLoad (18%).
        let best = select_best_server(&servers, None).unwrap();
        assert_eq!(best.name, "UK-LowLoad");
    }

    #[test]
    fn sort_modes_work() {
        let mut servers = vec![
            mk("Zeta", "NL", "Netherlands", 40, Some(25), true),
            mk("Alpha", "DE", "Germany", 15, Some(30), true),
            mk("Beta", "GB", "United Kingdom", 70, Some(10), true),
        ];
        sort_servers(&mut servers, SortBy::Ping);
        assert_eq!(servers[0].name, "Beta");
        sort_servers(&mut servers, SortBy::Load);
        assert_eq!(servers[0].name, "Alpha");
        sort_servers(&mut servers, SortBy::Country);
        assert_eq!(servers[0].name, "Alpha");
    }
}
