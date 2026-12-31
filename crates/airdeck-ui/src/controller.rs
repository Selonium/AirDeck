//! Background controller: owns all VPN/app state, runs async work on tokio, and pushes
//! display-ready JSON snapshots to QML through the bridge.

use crate::bridge::{self, Channel, qobject};
use crate::instance;
use crate::tray::{AirDeckTray, TrayCommand, spawn_tray};
use airdeck_core::account::{
    SessionStats, UserAccountInfo, fetch_web_userinfo, format_bytes, load_api_key,
    merge_account_info, parse_air_user_info, parse_bluetit_stats, save_api_key,
};
use airdeck_core::apps::{DesktopApp, discover_apps};
use airdeck_core::bluetit::{
    ConnectionInfo, Credentials, UserPreferences, VpnProtocol, VpnState, connect_and_wait,
    disconnect_and_wait, is_start_on_boot_enabled, load_credentials, load_preferences,
    query_bluetit_stats, query_status, query_user_info, save_credentials, save_preferences,
    set_start_on_boot,
};
use airdeck_core::diagnostics::{HealthSummary, check_health, collect_diagnostic_report};
use airdeck_core::servers::{
    AirServer, CountrySummary, SortBy, fetch_servers, load_cached_servers, probe_latencies,
    save_cached_servers, select_best_server, sort_servers, summarize_countries,
};
use airdeck_core::split_ipc::{HelperRequest, HelperStatus, SplitMode, send_request};
use airdeck_core::tab_proxy::{
    TAB_PROXY_ADDR, TabProxyStatus, query_tab_proxy_status, tab_proxy_config_path, toggle_tab_proxy,
};
use cxx_qt::CxxQtThread;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub enum Event {
    Ui(Value),
    Tray(TrayCommand),
    Tick,
    StatusPolled(VpnState),
    ServersLoaded(Result<Vec<AirServer>, String>),
    LatenciesProbed(Vec<AirServer>),
    AppsScanned(Vec<DesktopApp>, Result<HelperStatus, String>),
    SplitUpdated(Result<HelperStatus, String>),
    ConnectFinished(u64, Result<ConnectionInfo, String>),
    DisconnectFinished(u64),
    TabProxyPolled(TabProxyStatus),
    TabProxyDone(Result<(), String>),
    AccountLoaded(Result<UserAccountInfo, String>),
    StatsPolled(Option<SessionStats>),
    HealthChecked(HealthSummary),
    DiagnosticsReady(String),
    RaiseWindow(Option<i32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Fastest,
    Country(String),
    Server(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Disconnected { error: Option<String> },
    Connecting { text: String },
    Connected(ConnectionInfo),
    Disconnecting,
}

struct Controller {
    tx: UnboundedSender<Event>,
    qt: CxxQtThread<qobject::Backend>,
    tray: ksni::Handle<AirDeckTray>,

    phase: Phase,
    op_id: u64,
    last_rx_tx: Option<(u64, u64, Instant)>,
    down_mbps: f64,
    up_mbps: f64,

    servers: Vec<AirServer>,
    countries: Vec<CountrySummary>,
    servers_loading: bool,
    target: Target,
    last_country: Option<String>,
    sort_by: SortBy,

    protocol: VpnProtocol,
    kill_switch: bool,
    split_mode: SplitMode,
    start_on_boot: bool,
    connect_on_boot: bool,
    pending_auto_connect: bool,
    status_checked: bool,
    username: String,
    password: String,
    api_key: String,
    account: Option<UserAccountInfo>,
    account_loading: bool,
    account_error: Option<String>,
    last_account_fetch: Option<Instant>,
    session_stats: Option<SessionStats>,
    health: Option<HealthSummary>,
    diagnostics_loading: bool,
    diagnostics_report: String,
    diagnostics_seq: u64,
    settings_error: Option<String>,
    saved_seq: u64,

    apps: Vec<DesktopApp>,
    helper: Option<HelperStatus>,
    tab_proxy: Option<TabProxyStatus>,

    window_visible: bool,
    active_tab: String,
    popup_seq: u64,
    popup_anchor: Option<(i32, i32)>,
    popup_force_show: bool,
    initial_tab: i32,
    tick_count: u64,
    last_tun_present: bool,

    sent: [String; 6],
}

/// Starts the controller on its own thread and returns the event sender used by the bridge.
pub fn start(qt: CxxQtThread<qobject::Backend>) -> UnboundedSender<Event> {
    let (tx, rx) = unbounded_channel::<Event>();
    let tx_ret = tx.clone();

    std::thread::Builder::new()
        .name("airdeck-controller".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => return,
            };
            rt.block_on(run(tx, rx, qt));
        })
        .ok();

    tx_ret
}

async fn run(tx: UnboundedSender<Event>, mut rx: UnboundedReceiver<Event>, qt: CxxQtThread<qobject::Backend>) {
    // System tray (StatusNotifierItem: KDE, GNOME + AppIndicator, XFCE, Cinnamon, ...)
    let (tray_tx, mut tray_rx) = unbounded_channel::<TrayCommand>();
    let tray = spawn_tray(tray_tx);
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            while let Some(cmd) = tray_rx.recv().await {
                if tx.send(Event::Tray(cmd)).is_err() {
                    break;
                }
            }
        });
    }
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(3));
            loop {
                iv.tick().await;
                if tx.send(Event::Tick).is_err() {
                    break;
                }
            }
        });
    }

    // Listen for second-instance raise commands from `instance::acquire_or_notify`.
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let sock = instance::sock_path();
            let _ = std::fs::remove_file(&sock);
            let Ok(listener) = tokio::net::UnixListener::bind(&sock) else {
                return;
            };
            while let Ok((stream, _)) = listener.accept().await {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).await.is_ok() {
                    let trimmed = line.trim();
                    let tab_idx = trimmed.strip_prefix("tab ").map(tab_name_to_index);
                    if tx.send(Event::RaiseWindow(tab_idx)).is_err() {
                        break;
                    }
                }
            }
        });
    }

    let Credentials { username, password } = load_credentials();
    let api_key = load_api_key();
    let prefs = load_preferences();
    let start_hidden = std::env::args().any(|a| a == "--tray" || a == "--minimized");
    let initial_tab = parse_initial_tab_index();
    let mut cached_servers = load_cached_servers();
    sort_servers(&mut cached_servers, SortBy::Ping);
    let cached_countries = summarize_countries(&cached_servers);

    let mut c = Controller {
        tx: tx.clone(),
        qt,
        tray,
        phase: Phase::Disconnected { error: None },
        op_id: 0,
        last_rx_tx: None,
        down_mbps: 0.0,
        up_mbps: 0.0,
        servers: cached_servers,
        countries: cached_countries,
        servers_loading: true,
        target: prefs
            .last_connected_country
            .clone()
            .map(Target::Country)
            .unwrap_or(Target::Fastest),
        last_country: prefs.last_connected_country,
        sort_by: SortBy::Ping,
        protocol: VpnProtocol::WireGuard,
        kill_switch: false,
        split_mode: SplitMode::Exclude,
        start_on_boot: is_start_on_boot_enabled(),
        connect_on_boot: prefs.connect_on_boot,
        pending_auto_connect: prefs.connect_on_boot,
        status_checked: false,
        username,
        password,
        api_key,
        account: None,
        account_loading: false,
        account_error: None,
        last_account_fetch: None,
        session_stats: None,
        health: None,
        diagnostics_loading: false,
        diagnostics_report: String::new(),
        diagnostics_seq: 0,
        settings_error: None,
        saved_seq: 0,
        apps: Vec::new(),
        helper: None,
        tab_proxy: None,
        window_visible: false,
        active_tab: ["vpn", "locations", "apps", "account", "settings"][initial_tab as usize].into(),
        popup_seq: 0,
        popup_anchor: None,
        popup_force_show: false,
        initial_tab,
        tick_count: 0,
        last_tun_present: std::path::Path::new("/sys/class/net/tun0").exists(),
        sent: Default::default(),
    };

    c.spawn_status_poll();
    c.spawn_server_fetch();
    c.spawn_apps_scan();
    c.spawn_tab_proxy_poll();
    c.spawn_health_check();
    if !c.username.trim().is_empty() || !c.api_key.trim().is_empty() {
        c.spawn_account_fetch(false);
    }
    if !start_hidden {
        c.popup_seq += 1;
    }
    c.publish();

    while let Some(ev) = rx.recv().await {
        c.handle(ev);
        c.publish();
    }
}

impl Controller {
    // ---------------------------------------------------------------- async spawners

    fn spawn_status_poll(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Event::StatusPolled(query_status().await));
        });
    }

    fn spawn_server_fetch(&mut self) {
        self.servers_loading = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let res = fetch_servers().await.map_err(|e| e.to_string());
            let _ = tx.send(Event::ServersLoaded(res));
        });
    }

    fn spawn_probe(&self) {
        if self.servers.is_empty() {
            return;
        }
        let list = self.servers.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Event::LatenciesProbed(probe_latencies(list).await));
        });
    }

    fn spawn_apps_scan(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let apps = tokio::task::spawn_blocking(discover_apps)
                .await
                .unwrap_or_default();
            let helper = send_request(&HelperRequest::Status)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(Event::AppsScanned(apps, helper));
        });
    }

    fn spawn_tab_proxy_poll(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Event::TabProxyPolled(query_tab_proxy_status().await));
        });
    }

    fn spawn_account_fetch(&mut self, force: bool) {
        if !force {
            if let Some(last) = self.last_account_fetch {
                if last.elapsed() < Duration::from_secs(30) {
                    return;
                }
            }
        }
        let has_creds = !self.username.trim().is_empty() && !self.password.trim().is_empty();
        let api_key = self.api_key.trim().to_string();
        if !has_creds && api_key.is_empty() {
            self.account = None;
            self.account_loading = false;
            self.account_error = None;
            return;
        }
        self.account_loading = true;
        self.last_account_fetch = Some(Instant::now());
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let (gc_res, web_res) = tokio::join!(
                async {
                    if has_creds {
                        Some(query_user_info().await)
                    } else {
                        None
                    }
                },
                async {
                    if !api_key.is_empty() {
                        Some(fetch_web_userinfo(&api_key).await)
                    } else {
                        None
                    }
                }
            );

            let mut gc_err: Option<String> = None;
            let goldcrest = match gc_res {
                Some(Ok(out)) => parse_air_user_info(&out),
                Some(Err(e)) => {
                    gc_err = Some(e.to_string());
                    None
                }
                None => None,
            };

            let mut api_err: Option<String> = None;
            let web = match web_res {
                Some(Ok(info)) => Some(info),
                Some(Err(e)) => {
                    api_err = Some(e);
                    None
                }
                None => None,
            };

            let ev = match merge_account_info(goldcrest, web, api_err.clone()) {
                Some(info) => Event::AccountLoaded(Ok(info)),
                None => Event::AccountLoaded(Err(gc_err
                    .or(api_err)
                    .unwrap_or_else(|| "Unable to load AirVPN account info.".into()))),
            };
            let _ = tx.send(ev);
        });
    }

    fn spawn_stats_poll(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let stats = query_bluetit_stats()
                .await
                .ok()
                .and_then(|out| parse_bluetit_stats(&out));
            let _ = tx.send(Event::StatsPolled(stats));
        });
    }

    fn spawn_health_check(&self) {
        let helper = self.helper.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let summary = tokio::task::spawn_blocking(move || check_health(helper.as_ref()))
                .await
                .ok();
            if let Some(s) = summary {
                let _ = tx.send(Event::HealthChecked(s));
            }
        });
    }

    // ---------------------------------------------------------------- event handling

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Ui(v) => self.handle_ui(v),
            Event::Tray(cmd) => self.handle_tray(cmd),

            Event::Tick => {
                self.tick_count = self.tick_count.wrapping_add(1);
                let tun_present = std::path::Path::new("/sys/class/net/tun0").exists();
                let tun_changed = tun_present != self.last_tun_present;
                self.last_tun_present = tun_present;
                if !matches!(self.phase, Phase::Connecting { .. } | Phase::Disconnecting)
                    && (self.window_visible || tun_changed || self.tick_count % 10 == 0)
                {
                    self.spawn_status_poll();
                }
                if self.window_visible && self.active_tab == "apps" && self.tick_count % 5 == 0 {
                    self.spawn_apps_scan();
                }
                if self.window_visible
                    && self.active_tab == "account"
                    && matches!(self.phase, Phase::Connected(_))
                    && self.tick_count % 2 == 0
                {
                    self.spawn_stats_poll();
                }
            }

            Event::StatusPolled(polled) => {
                if matches!(self.phase, Phase::Connecting { .. } | Phase::Disconnecting) {
                    return;
                }
                self.status_checked = true;
                match polled {
                    VpnState::Connected(info) => {
                        self.pending_auto_connect = false;
                        self.update_rates(&info);
                        self.remember_country_of(&info.server_name);
                        self.phase = Phase::Connected(info);
                    }
                    VpnState::Disconnected => {
                        self.reset_rates();
                        self.session_stats = None;
                        let keep = match &self.phase {
                            Phase::Disconnected { error } => error.clone(),
                            _ => None,
                        };
                        self.phase = Phase::Disconnected { error: keep };
                        self.maybe_auto_connect();
                    }
                    VpnState::Unavailable(reason) => {
                        if reason.contains("not primary owner") {
                            return;
                        }
                        self.reset_rates();
                        self.phase = Phase::Disconnected { error: Some(reason) };
                    }
                }
                self.sync_tray();
            }

            Event::ServersLoaded(Ok(mut list)) => {
                self.servers_loading = false;
                save_cached_servers(&list);
                sort_servers(&mut list, self.sort_by);
                self.countries = summarize_countries(&list);
                self.servers = list;
                self.spawn_probe();
                self.maybe_auto_connect();
            }
            Event::ServersLoaded(Err(e)) => {
                self.servers_loading = false;
                if self.servers.is_empty()
                    && matches!(self.phase, Phase::Disconnected { error: None })
                {
                    self.phase = Phase::Disconnected {
                        error: Some(format!("Couldn't load the server list: {e}")),
                    };
                }
            }
            Event::LatenciesProbed(mut list) => {
                sort_servers(&mut list, self.sort_by);
                self.countries = summarize_countries(&list);
                self.servers = list;
            }

            Event::AppsScanned(apps, helper) => {
                self.apps = apps;
                if let Ok(h) = helper {
                    self.kill_switch = h.kill_switch;
                    self.split_mode = h.split_mode;
                    self.helper = Some(h);
                }
                self.spawn_health_check();
            }
            Event::SplitUpdated(Ok(h)) => {
                self.kill_switch = h.kill_switch;
                self.split_mode = h.split_mode;
                self.helper = Some(h);
                self.settings_error = None;
                self.spawn_health_check();
            }
            Event::SplitUpdated(Err(e)) => {
                self.settings_error = Some(format!("Split tunneling service error: {e}"));
                if let Some(h) = &self.helper {
                    self.kill_switch = h.kill_switch;
                    self.split_mode = h.split_mode;
                }
                self.spawn_health_check();
            }
            Event::RaiseWindow(tab_idx) => {
                if let Some(idx) = tab_idx {
                    self.initial_tab = idx;
                }
                self.popup_force_show = true;
                self.popup_seq += 1;
            }

            Event::ConnectFinished(op, res) => {
                if op != self.op_id {
                    return;
                }
                match res {
                    Ok(info) => {
                        self.update_rates(&info);
                        self.remember_country_of(&info.server_name);
                        self.phase = Phase::Connected(info);
                        self.spawn_stats_poll();
                        tokio::spawn(async {
                            let _ = send_request(&HelperRequest::RefreshNow).await;
                        });
                    }
                    Err(e) => {
                        self.reset_rates();
                        self.phase = Phase::Disconnected { error: Some(e) };
                    }
                }
                self.sync_tray();
            }
            Event::DisconnectFinished(op) => {
                if op != self.op_id {
                    return;
                }
                self.reset_rates();
                self.session_stats = None;
                self.phase = Phase::Disconnected { error: None };
                self.sync_tray();
                tokio::spawn(async {
                    let _ = send_request(&HelperRequest::RefreshNow).await;
                });
                self.spawn_probe();
            }

            Event::TabProxyPolled(st) => self.tab_proxy = Some(st),
            Event::TabProxyDone(res) => {
                self.settings_error = res.err();
                self.spawn_tab_proxy_poll();
            }
            Event::AccountLoaded(Ok(info)) => {
                self.account_loading = false;
                self.account_error = None;
                self.account = Some(info);
            }
            Event::AccountLoaded(Err(e)) => {
                self.account_loading = false;
                self.account_error = Some(e);
            }
            Event::StatsPolled(stats) => {
                self.session_stats = stats;
            }
            Event::HealthChecked(summary) => {
                self.health = Some(summary);
            }
            Event::DiagnosticsReady(report) => {
                self.diagnostics_loading = false;
                self.diagnostics_report = report;
                self.diagnostics_seq += 1;
            }
        }
    }

    fn handle_ui(&mut self, v: Value) {
        let cmd = v.get("cmd").and_then(Value::as_str).unwrap_or("");
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);

        match cmd {
            "connect" => {
                self.pending_auto_connect = false;
                let t = self.target.clone();
                self.begin_connect(t);
            }
            "disconnect" => {
                self.pending_auto_connect = false;
                self.begin_disconnect();
            }
            "pick" => {
                self.pending_auto_connect = false;
                let value = s("value");
                let target = match s("kind").as_str() {
                    "country" => Target::Country(value),
                    "server" => Target::Server(value),
                    _ => Target::Fastest,
                };
                self.target = target.clone();
                self.begin_connect(target);
            }
            "sort" => {
                self.sort_by = match s("value").as_str() {
                    "load" => SortBy::Load,
                    "name" => SortBy::Country,
                    _ => SortBy::Ping,
                };
                sort_servers(&mut self.servers, self.sort_by);
            }
            "refresh_servers" => self.spawn_server_fetch(),
            "toggle_app" => {
                let id = s("id");
                let Some(app) = self.apps.iter().find(|a| a.id == id).cloned() else {
                    return;
                };
                let req = HelperRequest::SetBypass {
                    app_id: app.id,
                    display_name: app.name,
                    exec_names: app.exec_names,
                    enabled: b("value"),
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = send_request(&req).await.map_err(|e| e.to_string());
                    let _ = tx.send(Event::SplitUpdated(res));
                });
            }
            "kill_switch" => {
                let enabled = b("value");
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = send_request(&HelperRequest::SetKillSwitch { enabled })
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(Event::SplitUpdated(res));
                });
            }
            "split_mode" => {
                let mode = if s("value") == "include" {
                    SplitMode::Include
                } else {
                    SplitMode::Exclude
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = send_request(&HelperRequest::SetSplitMode { mode })
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(Event::SplitUpdated(res));
                });
            }
            "protocol" => {
                self.protocol = if s("value") == "openvpn" {
                    VpnProtocol::OpenVpn
                } else {
                    VpnProtocol::WireGuard
                };
            }
            "start_on_boot" => {
                let enabled = b("value");
                match set_start_on_boot(enabled) {
                    Ok(()) => {
                        self.start_on_boot = enabled;
                        self.settings_error = None;
                        if !enabled && self.connect_on_boot {
                            self.connect_on_boot = false;
                            self.persist_preferences();
                        }
                    }
                    Err(e) => {
                        self.settings_error = Some(format!("Couldn't update startup setting: {e}"));
                        self.start_on_boot = is_start_on_boot_enabled();
                    }
                }
            }
            "connect_on_boot" => {
                let enabled = b("value");
                if enabled && !self.start_on_boot {
                    match set_start_on_boot(true) {
                        Ok(()) => self.start_on_boot = true,
                        Err(e) => {
                            self.settings_error =
                                Some(format!("Couldn't enable Start on boot: {e}"));
                            self.start_on_boot = is_start_on_boot_enabled();
                            return;
                        }
                    }
                }
                self.connect_on_boot = enabled;
                self.persist_preferences();
                self.settings_error = None;
            }
            "tab_proxy" => {
                let enable = b("value");
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(Event::TabProxyDone(toggle_tab_proxy(enable).await));
                });
            }
            "refresh_account" => {
                self.spawn_account_fetch(true);
                self.spawn_stats_poll();
            }
            "save_account" => {
                let user = s("username");
                let pass = s("password");
                let key = s("apiKey");
                if !user.trim().is_empty() {
                    self.username = user.trim().to_string();
                }
                if !pass.is_empty() {
                    self.password = pass;
                }
                if !key.trim().is_empty() {
                    if let Err(e) = save_api_key(&key) {
                        self.account_error = Some(e.to_string());
                        return;
                    }
                    self.api_key = key.trim().to_string();
                }
                match save_credentials(&self.username, &self.password, self.protocol) {
                    Ok(()) => {
                        self.settings_error = None;
                        self.account_error = None;
                        self.saved_seq += 1;
                        if let Phase::Disconnected { error: Some(_) } = self.phase {
                            self.phase = Phase::Disconnected { error: None };
                        }
                        self.spawn_account_fetch(true);
                    }
                    Err(e) => self.account_error = Some(e.to_string()),
                }
            }
            "clear_api_key" => {
                if let Err(e) = save_api_key("") {
                    self.account_error = Some(e.to_string());
                } else {
                    self.api_key.clear();
                    self.account_error = None;
                    self.saved_seq += 1;
                    self.spawn_account_fetch(true);
                }
            }
            "copy_diagnostics" => {
                self.diagnostics_loading = true;
                let helper = self.helper.clone();
                let tab_proxy_active = self.tab_proxy.as_ref().map(|t| t.active).unwrap_or(false);
                let vpn_summary = match &self.phase {
                    Phase::Connected(info) => format!("Connected ({})", info.protocol),
                    Phase::Connecting { .. } => "Connecting".into(),
                    Phase::Disconnecting => "Disconnecting".into(),
                    Phase::Disconnected { error: Some(_) } => "Disconnected (error)".into(),
                    Phase::Disconnected { error: None } => "Disconnected".into(),
                };
                let username = self.username.clone();
                let password = self.password.clone();
                let api_key = self.api_key.clone();
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let report = tokio::task::spawn_blocking(move || {
                        collect_diagnostic_report(
                            env!("CARGO_PKG_VERSION"),
                            helper.as_ref(),
                            tab_proxy_active,
                            &vpn_summary,
                            &username,
                            &password,
                            &api_key,
                        )
                    })
                    .await
                    .unwrap_or_else(|e| format!("Failed to collect diagnostics: {e}"));
                    let _ = tx.send(Event::DiagnosticsReady(report));
                });
            }
            "window_visible" => {
                self.window_visible = b("value");
                self.sync_tray();
                if self.window_visible {
                    self.spawn_status_poll();
                    match self.active_tab.as_str() {
                        "apps" => self.spawn_apps_scan(),
                        "account" => {
                            self.spawn_account_fetch(false);
                            self.spawn_stats_poll();
                        }
                        "settings" => {
                            self.start_on_boot = is_start_on_boot_enabled();
                            self.spawn_health_check();
                        }
                        _ => {}
                    }
                }
            }
            "tab" => {
                self.active_tab = s("value");
                self.settings_error = None;
                match self.active_tab.as_str() {
                    "apps" => self.spawn_apps_scan(),
                    "account" => {
                        self.spawn_account_fetch(false);
                        self.spawn_stats_poll();
                    }
                    "settings" => {
                        self.start_on_boot = is_start_on_boot_enabled();
                        self.spawn_tab_proxy_poll();
                        self.spawn_health_check();
                    }
                    _ => {}
                }
            }
            "quit" => std::process::exit(0),
            _ => {}
        }
    }

    fn handle_tray(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::Show => {
                if !self.window_visible {
                    self.popup_force_show = true;
                    self.popup_seq += 1;
                }
            }
            TrayCommand::Toggle(pos) => {
                if pos.is_some() {
                    self.popup_anchor = pos;
                }
                self.popup_force_show = false;
                self.popup_seq += 1;
            }
            TrayCommand::QuickConnect => {
                self.pending_auto_connect = false;
                let t = self
                    .last_country
                    .clone()
                    .map(Target::Country)
                    .unwrap_or_else(|| self.target.clone());
                self.begin_connect(t);
            }
            TrayCommand::ConnectCountry(cc) => {
                self.pending_auto_connect = false;
                self.target = Target::Country(cc.clone());
                self.begin_connect(Target::Country(cc));
            }
            TrayCommand::Disconnect => {
                self.pending_auto_connect = false;
                self.begin_disconnect();
            }
            TrayCommand::Quit => std::process::exit(0),
        }
    }

    // ---------------------------------------------------------------- connection state machine

    fn resolve(&self, target: &Target) -> Result<AirServer, String> {
        match target {
            Target::Fastest => select_best_server(&self.servers, None)
                .cloned()
                .map_err(|e| e.to_string()),
            Target::Country(cc) => select_best_server(&self.servers, Some(cc))
                .cloned()
                .map_err(|e| e.to_string()),
            Target::Server(name) => self
                .servers
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(name))
                .cloned()
                .ok_or_else(|| format!("Server {name} isn't in the server list.")),
        }
    }

    fn begin_connect(&mut self, target: Target) {
        if self.username.trim().is_empty() || self.password.trim().is_empty() {
            self.phase = Phase::Disconnected {
                error: Some("Add your AirVPN username and password in Settings to connect.".into()),
            };
            if !self.window_visible {
                self.popup_seq += 1;
            }
            return;
        }
        let server = match self.resolve(&target) {
            Ok(s) => s,
            Err(e) => {
                self.phase = Phase::Disconnected { error: Some(e) };
                return;
            }
        };

        let _ = save_credentials(&self.username, &self.password, self.protocol);
        self.remember_country(&server.country_code);

        self.op_id += 1;
        let op = self.op_id;
        let name = server.name.clone();
        self.phase = Phase::Connecting {
            text: format!("{}, {} ({})", server.city, server.country_name, server.name),
        };
        self.sync_tray();

        let tx = self.tx.clone();
        let proto = self.protocol;
        let lock = self.kill_switch;
        let ips = if !server.entry_ipv4s.is_empty() {
            server.entry_ipv4s.clone()
        } else if !server.ipv4.is_empty() {
            vec![server.ipv4.clone()]
        } else {
            Vec::new()
        };
        tokio::spawn(async move {
            if !ips.is_empty() {
                let _ = send_request(&HelperRequest::SetVpnEndpoints { ips }).await;
            }
            let res = connect_and_wait(&name, proto, lock)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(Event::ConnectFinished(op, res));
        });
    }

    fn begin_disconnect(&mut self) {
        self.op_id += 1;
        let op = self.op_id;
        self.phase = Phase::Disconnecting;
        self.reset_rates();
        self.sync_tray();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = disconnect_and_wait().await;
            let _ = tx.send(Event::DisconnectFinished(op));
        });
    }

    fn update_rates(&mut self, info: &ConnectionInfo) {
        let now = Instant::now();
        if let Some((rx, tx, t)) = self.last_rx_tx {
            let dt = now.duration_since(t).as_secs_f64().max(0.2);
            self.down_mbps = (info.rx_bytes.saturating_sub(rx) as f64 * 8.0) / (dt * 1e6);
            self.up_mbps = (info.tx_bytes.saturating_sub(tx) as f64 * 8.0) / (dt * 1e6);
        }
        self.last_rx_tx = Some((info.rx_bytes, info.tx_bytes, now));
    }

    fn reset_rates(&mut self) {
        self.last_rx_tx = None;
        self.down_mbps = 0.0;
        self.up_mbps = 0.0;
    }

    fn remember_country_of(&mut self, server_name: &str) {
        if let Some(cc) = self
            .servers
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(server_name))
            .map(|s| s.country_code.clone())
        {
            self.remember_country(&cc);
        }
    }

    fn persist_preferences(&self) {
        save_preferences(&UserPreferences {
            last_connected_country: self.last_country.clone(),
            connect_on_boot: self.connect_on_boot,
        });
    }

    fn maybe_auto_connect(&mut self) {
        if !self.pending_auto_connect
            || !self.status_checked
            || self.servers.is_empty()
            || !matches!(self.phase, Phase::Disconnected { .. })
        {
            return;
        }
        self.pending_auto_connect = false;
        if !self.username.trim().is_empty() && !self.password.trim().is_empty() {
            let t = self.target.clone();
            self.begin_connect(t);
        }
    }

    fn remember_country(&mut self, cc: &str) {
        let cc = cc.trim().to_uppercase();
        if cc.is_empty() || self.last_country.as_deref() == Some(cc.as_str()) {
            return;
        }
        self.last_country = Some(cc);
        self.persist_preferences();
    }

    fn sync_tray(&self) {
        let (connected, line) = match &self.phase {
            Phase::Connected(info) => (
                true,
                if info.location.is_empty() {
                    format!("Connected to {}", info.server_name)
                } else {
                    format!("Connected to {} ({})", info.server_name, info.location)
                },
            ),
            Phase::Connecting { text } => (false, format!("Connecting to {text}")),
            Phase::Disconnecting => (false, "Disconnecting".into()),
            Phase::Disconnected { .. } => (false, "Unprotected".into()),
        };
        let open = self.window_visible;
        self.tray.update(move |t| {
            t.connected = connected;
            t.window_open = open;
            t.status_line = line;
        });
    }

    // ---------------------------------------------------------------- snapshots

    fn country_name(&self, cc: &str) -> String {
        self.countries
            .iter()
            .find(|c| c.country_code.eq_ignore_ascii_case(cc))
            .map(|c| c.country_name.clone())
            .unwrap_or_else(|| cc.to_string())
    }

    fn describe_target(&self) -> (String, String) {
        match &self.target {
            Target::Fastest => {
                let detail = match select_best_server(&self.servers, None) {
                    Ok(s) => format!("Now: {}, {}", s.city, s.country_name),
                    Err(_) if self.servers_loading => "Loading servers…".into(),
                    Err(_) => "Fastest country, least busy server".into(),
                };
                ("Automatic".into(), detail)
            }
            Target::Country(cc) => {
                let detail = match select_best_server(&self.servers, Some(cc)) {
                    Ok(s) => format!("Least busy server: {} ({})", s.name, s.city),
                    Err(_) => "Least busy server in this country".into(),
                };
                (self.country_name(cc), detail)
            }
            Target::Server(name) => match self.servers.iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
                Some(s) => (s.name.clone(), format!("{}, {}", s.city, s.country_name)),
                None => (name.clone(), "Specific server".into()),
            },
        }
    }

    fn status_json(&self) -> Value {
        let (loc_title, loc_detail) = self.describe_target();
        let bypass_count = self.helper.as_ref().map(|h| h.rules.len()).unwrap_or(0);
        let base = json!({
            "locTitle": loc_title,
            "locDetail": loc_detail,
            "bypassCount": bypass_count,
            "splitMode": if self.split_mode == SplitMode::Include { "include" } else { "exclude" },
        });

        let mut obj = match &self.phase {
            Phase::Disconnected { error } => {
                let err = error.clone().unwrap_or_default();
                let lower = err.to_lowercase();
                json!({
                    "phase": "disconnected",
                    "error": err,
                    "errorIsAuth": lower.contains("password") || lower.contains("username") || lower.contains("settings"),
                })
            }
            Phase::Connecting { text } => json!({ "phase": "connecting", "detail": text }),
            Phase::Disconnecting => json!({ "phase": "disconnecting" }),
            Phase::Connected(info) => {
                let meta = self
                    .servers
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(&info.server_name));
                let place = meta
                    .map(|s| format!("{}, {}", s.city, s.country_name))
                    .unwrap_or_else(|| info.location.clone());
                let load = info
                    .load_pct
                    .map(i64::from)
                    .or_else(|| meta.map(|s| i64::from(s.load_pct)))
                    .map(|l| l.min(100))
                    .unwrap_or(-1);
                let ping = meta.and_then(|s| s.ping_ms).map(i64::from).unwrap_or(-1);
                json!({
                    "phase": "connected",
                    "place": place,
                    "server": info.server_name,
                    "protocol": info.protocol,
                    "load": load,
                    "ping": ping,
                    "down": format!("{:.1} Mbps", self.down_mbps),
                    "up": format!("{:.1} Mbps", self.up_mbps),
                })
            }
        };
        if let (Some(o), Some(b)) = (obj.as_object_mut(), base.as_object()) {
            for (k, val) in b {
                o.insert(k.clone(), val.clone());
            }
        }
        obj
    }

    fn locations_json(&self) -> Value {
        let mut countries = self.countries.clone();
        match self.sort_by {
            SortBy::Ping => countries.sort_by_key(|c| (c.best_ping_ms.unwrap_or(u32::MAX), c.lowest_load_pct)),
            SortBy::Load => countries.sort_by_key(|c| (c.lowest_load_pct, c.best_ping_ms.unwrap_or(u32::MAX))),
            SortBy::Country => countries.sort_by(|a, b| a.country_name.cmp(&b.country_name)),
        }
        let countries: Vec<Value> = countries
            .iter()
            .map(|c| {
                json!({
                    "code": c.country_code,
                    "name": c.country_name,
                    "count": c.server_count,
                    "best": c.best_server_name,
                    "load": c.lowest_load_pct.min(100),
                    "ping": c.best_ping_ms.map(i64::from).unwrap_or(-1),
                    "selected": self.target == Target::Country(c.country_code.clone()),
                })
            })
            .collect();
        let servers: Vec<Value> = self
            .servers
            .iter()
            .filter(|s| s.healthy)
            .map(|s| {
                json!({
                    "name": s.name,
                    "city": s.city,
                    "country": s.country_name,
                    "code": s.country_code,
                    "load": s.load_pct.min(100),
                    "ping": s.ping_ms.map(i64::from).unwrap_or(-1),
                    "selected": self.target == Target::Server(s.name.clone()),
                })
            })
            .collect();
        let auto_sub = match select_best_server(&self.servers, None) {
            Ok(s) => format!("Now: {}, {}", s.city, s.country_name),
            Err(_) => "Fastest country, least busy server".into(),
        };
        json!({
            "loading": self.servers_loading,
            "sortBy": match self.sort_by { SortBy::Ping => "ping", SortBy::Load => "load", SortBy::Country => "name" },
            "autoSub": auto_sub,
            "autoSelected": self.target == Target::Fastest,
            "countries": countries,
            "servers": servers,
        })
    }

    fn apps_json(&self) -> Value {
        let bypassed: HashSet<String> = self
            .helper
            .as_ref()
            .map(|h| h.rules.iter().map(|r| r.app_id.to_lowercase()).collect())
            .unwrap_or_default();

        let mut rows: Vec<(u8, &DesktopApp, bool)> = self
            .apps
            .iter()
            .map(|a| {
                let is_bypassed = bypassed.contains(&a.id.to_lowercase());
                let group = if is_bypassed {
                    0
                } else if a.is_running() {
                    1
                } else {
                    2
                };
                (group, a, is_bypassed)
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));

        let apps: Vec<Value> = rows
            .into_iter()
            .map(|(group, a, is_bypassed)| {
                let comment = if a.comment.eq_ignore_ascii_case(&a.name) { "" } else { a.comment.as_str() };
                json!({
                    "id": a.id,
                    "name": a.name,
                    "comment": comment,
                    "icon": if a.icon.is_empty() { "application-x-executable" } else { a.icon.as_str() },
                    "bypassed": is_bypassed,
                    "section": match group {
                        0 => if self.split_mode == SplitMode::Include { "Using VPN" } else { "Bypassing VPN" },
                        1 => "Open now",
                        _ => "Installed apps",
                    },
                })
            })
            .collect();
        json!({
            "helperOk": self.helper.is_some(),
            "splitMode": if self.split_mode == SplitMode::Include { "include" } else { "exclude" },
            "apps": apps,
        })
    }

    fn account_json(&self) -> Value {
        let acc = self.account.as_ref();
        let sessions: Vec<Value> = acc
            .map(|a| {
                a.sessions
                    .iter()
                    .map(|s| {
                        let transferred = if s.bytes_in > 0 || s.bytes_out > 0 {
                            format!("↓ {}  ↑ {}", format_bytes(s.bytes_in), format_bytes(s.bytes_out))
                        } else {
                            String::new()
                        };
                        json!({
                            "deviceName": s.device_name,
                            "serverName": s.server_name,
                            "serverLocation": s.server_location,
                            "vpnIp": s.vpn_ip,
                            "exitIp": s.exit_ip,
                            "connectedSince": s.connected_since,
                            "transferred": transferred,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let live_stats = if matches!(self.phase, Phase::Connected(_)) {
            self.session_stats.as_ref().map(|ls| {
                json!({
                    "server": ls.server,
                    "keyName": ls.key_name,
                    "vpnType": ls.vpn_type,
                    "cipher": ls.cipher,
                    "serverIp": ls.server_ip,
                    "port": ls.port,
                    "protocol": ls.protocol,
                    "pushedDns": ls.pushed_dns,
                    "uptime": ls.uptime,
                    "startedAt": ls.started_at,
                    "transferredIn": ls.transferred_in,
                    "transferredOut": ls.transferred_out,
                    "currentRateIn": ls.current_rate_in,
                    "currentRateOut": ls.current_rate_out,
                    "maxRateIn": ls.max_rate_in,
                    "maxRateOut": ls.max_rate_out,
                })
            })
        } else {
            None
        };

        json!({
            "username": self.username,
            "hasPassword": !self.password.is_empty(),
            "hasApiKey": !self.api_key.trim().is_empty(),
            "loading": self.account_loading,
            "error": self.account_error.clone().unwrap_or_default(),
            "apiError": acc.and_then(|a| a.api_error.clone()).unwrap_or_default(),
            "savedSeq": self.saved_seq,
            "daysLeft": acc.and_then(|a| a.days_left),
            "expirationDate": acc.map(|a| a.expiration_date.clone()).unwrap_or_default(),
            "premium": acc.and_then(|a| a.premium),
            "registerDate": acc.and_then(|a| a.register_date.clone()).unwrap_or_default(),
            "credits": acc.and_then(|a| a.credits.clone()).unwrap_or_default(),
            "deviceKeys": acc.map(|a| a.device_keys.clone()).unwrap_or_default(),
            "maxDevices": acc.map(|a| a.max_devices).unwrap_or(5),
            "sessions": sessions,
            "liveStats": live_stats,
        })
    }

    fn settings_json(&self) -> Value {
        let health = self.health.as_ref().map(|h| {
            json!({
                "bluetit": { "level": h.bluetit.level, "detail": h.bluetit.detail },
                "helper": { "level": h.helper.level, "detail": h.helper.detail },
                "dbusGroup": { "level": h.dbus_group.level, "detail": h.dbus_group.detail },
            })
        });
        json!({
            "killSwitch": self.kill_switch,
            "splitMode": if self.split_mode == SplitMode::Include { "include" } else { "exclude" },
            "startOnBoot": self.start_on_boot,
            "connectOnBoot": self.connect_on_boot,
            "protocol": if self.protocol == VpnProtocol::OpenVpn { "openvpn" } else { "wireguard" },
            "username": self.username,
            "hasPassword": !self.password.is_empty(),
            "tabProxyActive": self.tab_proxy.as_ref().map(|t| t.active).unwrap_or(false),
            "tabProxyConfig": tab_proxy_config_path().display().to_string(),
            "proxyAddr": TAB_PROXY_ADDR,
            "health": health,
            "diagnosticsLoading": self.diagnostics_loading,
            "diagnosticsSeq": self.diagnostics_seq,
            "diagnosticsReport": self.diagnostics_report,
            "error": self.settings_error.clone().unwrap_or_default(),
            "savedSeq": self.saved_seq,
        })
    }

    fn popup_json(&self) -> Value {
        let (ax, ay) = self.popup_anchor.unwrap_or((-1, -1));
        json!({
            "seq": self.popup_seq,
            "ax": ax,
            "ay": ay,
            "initialTab": self.initial_tab,
            "forceShow": self.popup_force_show,
        })
    }

    fn publish(&mut self) {
        let snapshots = [
            (Channel::Status, self.status_json()),
            (Channel::Locations, self.locations_json()),
            (Channel::Apps, self.apps_json()),
            (Channel::Account, self.account_json()),
            (Channel::Settings, self.settings_json()),
            (Channel::Popup, self.popup_json()),
        ];
        for (i, (channel, value)) in snapshots.into_iter().enumerate() {
            let s = value.to_string();
            if self.sent[i] != s {
                self.sent[i] = s.clone();
                bridge::push(&self.qt, channel, s);
            }
        }
    }
}

fn tab_name_to_index(val: &str) -> i32 {
    match val {
        "locations" => 1,
        "apps" | "split" => 2,
        "account" => 3,
        "settings" | "browser" => 4,
        _ => 0,
    }
}

fn parse_initial_tab_index() -> i32 {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--tab" {
            if let Some(val) = args.next() {
                return tab_name_to_index(&val);
            }
        }
    }
    0
}
