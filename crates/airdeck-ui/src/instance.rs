//! Single-instance lock and local wake-to-show socket.
//!
//! Ensures only one `airdeck` process runs per user session. Launching `airdeck` again
//! forwards a `show` / `tab <name>` command to the running instance and exits cleanly.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn runtime_prefix() -> PathBuf {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(rt);
        if p.is_dir() {
            return p.join("airdeck");
        }
    }
    let uid = std::env::var("UID")
        .ok()
        .or_else(|| {
            fs::read_to_string("/proc/self/status").ok().and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("Uid:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .map(str::to_string)
            })
        })
        .unwrap_or_else(|| "0".into());
    PathBuf::from(format!("/tmp/airdeck-{uid}"))
}

pub fn lock_path() -> PathBuf {
    let mut p = runtime_prefix().into_os_string();
    p.push(".lock");
    PathBuf::from(p)
}

pub fn sock_path() -> PathBuf {
    let mut p = runtime_prefix().into_os_string();
    p.push(".sock");
    PathBuf::from(p)
}

pub struct InstanceGuard {
    _lock: File,
    sock: PathBuf,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sock);
    }
}

fn acquire_at(lock: &Path, sock: &Path, start_hidden: bool, tab: Option<&str>) -> Option<InstanceGuard> {
    if let Some(parent) = lock.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock)
        .ok()?;

    match file.try_lock() {
        Ok(()) => {
            let _ = fs::remove_file(sock);
            Some(InstanceGuard {
                _lock: file,
                sock: sock.to_path_buf(),
            })
        }
        Err(TryLockError::WouldBlock) => {
            if !start_hidden {
                if let Ok(mut stream) = UnixStream::connect(sock) {
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                    let msg = match tab {
                        Some(name) if !name.trim().is_empty() => format!("tab {}\n", name.trim()),
                        _ => "show\n".to_string(),
                    };
                    let _ = stream.write_all(msg.as_bytes());
                }
            }
            None
        }
        Err(TryLockError::Error(_)) => None,
    }
}

/// Acquires the per-session single-instance lock. If another instance already holds it,
/// optionally asks that instance to raise its popover and returns `None`.
pub fn acquire_or_notify(start_hidden: bool, tab: Option<&str>) -> Option<InstanceGuard> {
    acquire_at(&lock_path(), &sock_path(), start_hidden, tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_returns_none_while_lock_is_held() {
        let pid = std::process::id();
        let lock = PathBuf::from(format!("/tmp/airdeck-inst-test-{pid}.lock"));
        let sock = PathBuf::from(format!("/tmp/airdeck-inst-test-{pid}.sock"));
        let _ = fs::remove_file(&lock);
        let _ = fs::remove_file(&sock);

        let first = acquire_at(&lock, &sock, true, None);
        assert!(first.is_some());

        let second = acquire_at(&lock, &sock, true, None);
        assert!(second.is_none());

        drop(first);
        let third = acquire_at(&lock, &sock, true, None);
        assert!(third.is_some());

        drop(third);
        let _ = fs::remove_file(&lock);
        let _ = fs::remove_file(&sock);
    }
}
