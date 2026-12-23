// Purpose: Resolve home, config, cache and data paths against process-local overrides.
// Invariants: Distinguish a missing override from a masked path. Only absolute Linux XDG overrides take precedence over home-relative paths.
// Outbound module/file tree:
// crates/jcode-env/src/directories.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── external: dirs [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/directories.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
use super::overlay::overlay_path;

/// Overlay-aware `dirs::home_dir`.
pub fn home_dir() -> Option<std::path::PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match overlay_path(key) {
        Some(path) => path,
        None => dirs::home_dir(),
    }
}

/// Resolve an overlay-aware platform dir. `xdg` is the Linux override key,
/// `win` the Windows key, `linux`/`mac` are paths relative to home.
fn platform_dir(
    xdg: &str,
    win: &str,
    linux: &str,
    mac: &str,
    fallback: fn() -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        return match overlay_path(win) {
            Some(path) => path,
            None => fallback(),
        };
    }
    if cfg!(target_os = "linux")
        && let Some(path) = overlay_path(xdg).flatten().filter(|p| p.is_absolute())
    {
        return Some(path);
    }
    if cfg!(target_os = "linux") && overlay_path(xdg).is_some() || overlay_path("HOME").is_some() {
        let rel = if cfg!(target_os = "macos") {
            mac
        } else {
            linux
        };
        return home_dir().map(|home| home.join(rel));
    }
    fallback()
}

/// Overlay-aware `dirs::config_dir`.
pub fn config_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_CONFIG_HOME",
        "APPDATA",
        ".config",
        "Library/Application Support",
        dirs::config_dir,
    )
}

/// Overlay-aware `dirs::cache_dir`.
pub fn cache_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_CACHE_HOME",
        "LOCALAPPDATA",
        ".cache",
        "Library/Caches",
        dirs::cache_dir,
    )
}

/// Overlay-aware `dirs::data_dir`.
pub fn data_dir() -> Option<std::path::PathBuf> {
    platform_dir(
        "XDG_DATA_HOME",
        "APPDATA",
        ".local/share",
        "Library/Application Support",
        dirs::data_dir,
    )
}
