mod appmain;
mod bridge;
mod controller;
mod instance;
mod tray;

fn parse_cli_flags() -> (bool, Option<String>) {
    let mut start_hidden = false;
    let mut tab = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tray" | "--minimized" => start_hidden = true,
            "--tab" => {
                if let Some(val) = args.next() {
                    tab = Some(val);
                }
            }
            _ => {}
        }
    }
    (start_hidden, tab)
}

fn main() {
    let (start_hidden, tab) = parse_cli_flags();
    let Some(_instance_guard) = instance::acquire_or_notify(start_hidden, tab.as_deref()) else {
        return;
    };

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

    let code = appmain::ffi::airdeck_run();
    drop(_instance_guard);
    std::process::exit(code);
}
