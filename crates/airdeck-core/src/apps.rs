use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopApp {
    /// Stable identifier (lowercase executable basename, e.g. "steam", "firefox")
    pub id: String,
    /// Human-readable display name (e.g. "Steam", "Firefox")
    pub name: String,
    /// Executable names to match in /proc (e.g. ["steam", "steamwebhelper"])
    pub exec_names: Vec<String>,
    /// Currently active PIDs belonging to this app
    pub running_pids: Vec<u32>,
    /// Optional description / generic name
    pub comment: String,
    /// Freedesktop icon name or absolute icon path from the `.desktop` file
    #[serde(default)]
    pub icon: String,
}

impl DesktopApp {
    pub fn is_running(&self) -> bool {
        !self.running_pids.is_empty()
    }
}

/// Known companion child processes for popular desktop apps so toggling an app
/// like Steam or Discord cleanly bypasses all of its network-using helpers too.
fn companion_execs(exec_lower: &str) -> &'static [&'static str] {
    match exec_lower {
        "steam" | "steam-runtime" => &["steam", "steamwebhelper", "steam-runtime"],
        "discord" | "vesktop" => &["discord", "Discord", "vesktop"],
        "firefox" | "firefox-esr" => &["firefox", "firefox-esr", "firefox-bin"],
        "chromium" | "google-chrome" | "google-chrome-stable" => {
            &["chrome", "chromium", "google-chrome"]
        }
        "qbittorrent" => &["qbittorrent"],
        "spotify" => &["spotify"],
        _ => &[],
    }
}

/// Scan currently running user processes from `/proc` -> map of lowercase binary basename to PIDs.
pub fn scan_running_processes() -> HashMap<String, Vec<u32>> {
    let my_uid = current_uid();
    let mut map: HashMap<String, Vec<u32>> = HashMap::new();

    let Ok(entries) = fs::read_dir("/proc") else {
        return map;
    };

    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let proc_dir = entry.path();

        // Only include current user's processes (skip kernel/root daemons).
        if let Some(uid) = read_proc_uid(&proc_dir) {
            if uid != my_uid {
                continue;
            }
        } else {
            continue;
        }

        let exe_name = fs::read_link(proc_dir.join("exe"))
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
            .or_else(|| {
                fs::read_to_string(proc_dir.join("comm"))
                    .ok()
                    .map(|s| s.trim().to_string())
            });

        if let Some(name) = exe_name {
            let clean = name.trim_end_matches(" (deleted)").to_lowercase();
            if !clean.is_empty() && !is_system_noise(&clean) {
                map.entry(clean).or_default().push(pid);
            }
        }
    }

    map
}

fn current_uid() -> u32 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|u| u.parse::<u32>().ok())
        })
        .unwrap_or(1000)
}

fn read_proc_uid(proc_dir: &Path) -> Option<u32> {
    let status = fs::read_to_string(proc_dir.join("status")).ok()?;
    status
        .lines()
        .find(|l| l.starts_with("Uid:"))?
        .split_whitespace()
        .nth(1)?
        .parse::<u32>()
        .ok()
}

fn is_system_noise(name: &str) -> bool {
    matches!(
        name,
        "systemd"
            | "dbus-daemon"
            | "dbus-broker"
            | "plasmashell"
            | "kwin_wayland"
            | "kwin_x11"
            | "kded6"
            | "ksmserver"
            | "pipewire"
            | "wireplumber"
            | "pulseaudio"
            | "xdg-desktop-portal"
            | "bash"
            | "zsh"
            | "sh"
            | "sshd"
            | "airdeck"
            | "airdeck-ui"
    )
}

/// Scan installed `.desktop` applications and merge with live running processes.
/// Returns running apps first (alphabetically), followed by installed non-running apps.
pub fn discover_apps() -> Vec<DesktopApp> {
    let running = scan_running_processes();
    let mut by_id: HashMap<String, DesktopApp> = HashMap::new();

    let mut dirs_to_scan: Vec<PathBuf> = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Some(data_dir) = dirs::data_local_dir() {
        dirs_to_scan.push(data_dir.join("applications"));
        dirs_to_scan.push(data_dir.join("flatpak/exports/share/applications"));
    }

    for dir in dirs_to_scan {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(app) = parse_desktop_file(&path) {
                by_id.entry(app.id.clone()).or_insert(app);
            }
        }
    }

    // Attach live PIDs to discovered desktop apps.
    let mut matched_running: HashSet<String> = HashSet::new();
    for app in by_id.values_mut() {
        let mut pids = Vec::new();
        for exec in &app.exec_names {
            let key = exec.to_lowercase();
            if let Some(found) = running.get(&key) {
                pids.extend(found.iter().copied());
                matched_running.insert(key);
            }
        }
        pids.sort_unstable();
        pids.dedup();
        app.running_pids = pids;
    }

    let mut apps: Vec<DesktopApp> = by_id.into_values().collect();
    apps.sort_by(|a, b| {
        b.is_running()
            .cmp(&a.is_running())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    apps
}

fn parse_desktop_file(path: &Path) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = None;
    let mut exec = None;
    let mut comment = String::new();
    let mut icon = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut entry_type = String::new();

    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Name" if name.is_none() => name = Some(v.trim().to_string()),
                "Exec" if exec.is_none() => exec = Some(v.trim().to_string()),
                "Comment" if comment.is_empty() => comment = v.trim().to_string(),
                "GenericName" if comment.is_empty() => comment = v.trim().to_string(),
                "Icon" if icon.is_empty() => icon = v.trim().to_string(),
                "NoDisplay" => no_display = v.trim().eq_ignore_ascii_case("true"),
                "Hidden" => hidden = v.trim().eq_ignore_ascii_case("true"),
                "Type" => entry_type = v.trim().to_string(),
                _ => {}
            }
        }
    }

    if no_display || hidden || entry_type != "Application" {
        return None;
    }

    let name = name?;
    let exec_raw = exec?;
    let bin_name = extract_exec_basename(&exec_raw)?;
    let id = bin_name.to_lowercase();
    if is_system_noise(&id) {
        return None;
    }

    let mut exec_names = vec![id.clone()];
    for comp in companion_execs(&id) {
        if !exec_names.iter().any(|e| e.eq_ignore_ascii_case(comp)) {
            exec_names.push((*comp).to_string());
        }
    }

    Some(DesktopApp {
        id,
        name,
        exec_names,
        running_pids: Vec::new(),
        comment,
        icon,
    })
}

pub fn extract_exec_basename(exec_line: &str) -> Option<String> {
    let mut tokens = exec_line.split_whitespace();
    while let Some(tok) = tokens.next() {
        let clean = tok.trim_matches('"').trim_matches('\'');
        // Skip `env` and `FOO=bar` assignments
        if clean == "env" || clean.contains('=') {
            continue;
        }
        if clean == "flatpak" {
            // Look for app id after `run`
            for t in tokens.by_ref() {
                if !t.starts_with('-') && t != "run" {
                    return t.rsplit('.').next().map(|s| s.to_lowercase());
                }
            }
            return None;
        }
        let base = Path::new(clean).file_name()?.to_string_lossy().to_string();
        if !base.is_empty() {
            return Some(base);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exec_basename_with_env_and_args() {
        assert_eq!(
            extract_exec_basename("env DXVK_HUD=1 /usr/bin/steam %U").as_deref(),
            Some("steam")
        );
        assert_eq!(
            extract_exec_basename("/usr/lib/firefox/firefox --new-window %u").as_deref(),
            Some("firefox")
        );
    }
}
