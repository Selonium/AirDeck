mod appmain;
mod bridge;
mod controller;
mod tray;

fn main() {
    // The popover must sit directly above the tray icon. Wayland compositors don't let
    // normal windows choose their own position, so prefer XWayland when it's available.
    // Qt still loads the desktop's platform theme (KDE colours, fonts, icons) under xcb.
    if std::env::var_os("DISPLAY").is_some() && std::env::var_os("XAUTHORITY").is_none() {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
            if let Ok(entries) = std::fs::read_dir(rt) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().starts_with("xauth_") {
                        // SAFETY: called once at startup before any other threads exist.
                        unsafe { std::env::set_var("XAUTHORITY", entry.path()) };
                        break;
                    }
                }
            }
        }
    }

    if std::env::var_os("QT_QPA_PLATFORM").is_none() && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: called once at startup before any other threads exist.
        unsafe { std::env::set_var("QT_QPA_PLATFORM", "xcb") };
    }

    std::process::exit(appmain::ffi::airdeck_run());
}
