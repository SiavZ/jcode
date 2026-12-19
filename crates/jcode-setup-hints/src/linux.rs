// Purpose: Detect the active compositor, inspect installed shortcuts and prepare executable launch scripts and hints.
// Invariants: Honor XDG paths and explicit disablement and show only representable, installed bindings.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/linux_env.rs
// ├── crates/jcode-setup-hints/src/linux_env/desktop.rs
// ├── crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── external: Linux-settings [runtime]
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints/shortcut.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// └── crates/jcode-setup-hints/src/startup.rs
use super::*;
#[cfg(target_os = "linux")]
use notices::{LaunchHotkeyRow, compact_launch_hotkey_notice, launch_hotkey_notice_lines};
#[cfg(target_os = "linux")]
mod compositor;
#[cfg(target_os = "linux")]
mod desktop;
#[cfg(target_os = "linux")]
pub(super) use compositor::{install_linux_launch_hotkeys, uninstall_linux_launch_hotkeys};
// ===========================================================================
// Linux global launch hotkeys (niri, Hyprland/omarchy, sway, i3)
//
// Wayland clients cannot grab system-wide hotkeys, so on Linux we bind the
// keys in the compositor's own config. niri and Hyprland hot-reload their
// configs on save; sway/i3 get an explicit `reload` IPC call.
// ===========================================================================

/// Detect the running compositor/window manager from the session environment.
#[cfg(target_os = "linux")]
pub(super) fn detect_linux_compositor() -> Option<linux_env::LinuxCompositor> {
    linux_env::detect_compositor_from(&|key| {
        let Ok(value) = jcode_env::var(key) else {
            return None;
        };
        Some(value)
    })
}

/// Path to the niri config file, honoring `$XDG_CONFIG_HOME`.
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn niri_config_path() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("niri").join("config.kdl"))
}

/// `$XDG_CONFIG_HOME`, defaulting to `~/.config`.
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn xdg_config_home() -> Option<PathBuf> {
    jcode_env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| jcode_env::home_dir().map(|h| h.join(".config")))
}

/// Config file jcode manages for a flat (`#`-commented) compositor config.
/// For i3 the legacy `~/.i3/config` location is honored when the XDG path is
/// missing. GNOME/KDE do not use a spliceable config file and return `None`.
#[cfg(target_os = "linux")]
fn flat_compositor_config_path(comp: linux_env::LinuxCompositor) -> Option<PathBuf> {
    use linux_env::LinuxCompositor;
    let base = xdg_config_home()?;
    match comp {
        LinuxCompositor::Niri => niri_config_path(),
        LinuxCompositor::Hyprland => Some(base.join("hypr").join("hyprland.conf")),
        LinuxCompositor::Sway => Some(base.join("sway").join("config")),
        LinuxCompositor::Bspwm => Some(base.join("sxhkd").join("sxhkdrc")),
        LinuxCompositor::I3 => {
            let xdg = base.join("i3").join("config");
            if xdg.exists() {
                return Some(xdg);
            }
            let legacy = jcode_env::home_dir()?.join(".i3").join("config");
            if legacy.exists() {
                Some(legacy)
            } else {
                Some(xdg)
            }
        }
        LinuxCompositor::Gnome
        | LinuxCompositor::Kde
        | LinuxCompositor::Cinnamon
        | LinuxCompositor::Mate
        | LinuxCompositor::Xfce => None,
    }
}

/// KDE's global-shortcuts registry file.
#[cfg(target_os = "linux")]
fn kde_globalshortcutsrc_path() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("kglobalshortcutsrc"))
}

/// Directory for jcode's hidden KDE launcher desktop files.
#[cfg(target_os = "linux")]
fn kde_applications_dir() -> Option<PathBuf> {
    let base = jcode_env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| jcode_env::home_dir().map(|h| h.join(".local").join("share")))?;
    Some(base.join("applications"))
}

/// The config file jcode would manage for the *current* session's compositor.
#[cfg(target_os = "linux")]
fn linux_hotkey_config_path(comp: linux_env::LinuxCompositor) -> Option<PathBuf> {
    match comp {
        linux_env::LinuxCompositor::Niri => niri_config_path(),
        linux_env::LinuxCompositor::Kde => kde_globalshortcutsrc_path(),
        other => flat_compositor_config_path(other),
    }
}

/// The sentinel that marks jcode's managed region in `path` for `comp`.
#[cfg(target_os = "linux")]
fn linux_hotkey_sentinel(comp: linux_env::LinuxCompositor) -> &'static str {
    match comp {
        linux_env::LinuxCompositor::Niri => linux_niri::NIRI_BLOCK_BEGIN,
        _ => linux_env::HASH_BLOCK_BEGIN,
    }
}

/// Whether jcode's launch hotkeys are already installed for `comp`.
#[cfg(target_os = "linux")]
pub(super) fn linux_hotkeys_installed(comp: linux_env::LinuxCompositor) -> bool {
    use linux_env::LinuxCompositor;
    match comp {
        LinuxCompositor::Gnome => gnome_keybinding_list().contains("/jcode-launch-"),
        LinuxCompositor::Cinnamon => {
            dconf_read("/org/cinnamon/desktop/keybindings/custom-list").contains("jcode-launch-")
        }
        LinuxCompositor::Mate => {
            dconf_list("/org/mate/desktop/keybindings/").contains("jcode-launch-")
        }
        LinuxCompositor::Xfce => xfce_shortcut_commands_text().contains("/launch_jcode_"),
        LinuxCompositor::Kde => kde_globalshortcutsrc_path().is_some_and(|p| {
            std::fs::read_to_string(p).is_ok_and(|text| text.contains("[services][jcode-launch-"))
        }),
        other => linux_hotkey_config_path(other).is_some_and(|p| {
            std::fs::read_to_string(p).is_ok_and(|text| text.contains(linux_hotkey_sentinel(other)))
        }),
    }
}

#[cfg(any(test, target_os = "linux"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinuxHotkeySetupAction {
    None,
    Install,
    Refresh,
}

#[cfg(any(test, target_os = "linux"))]
pub(super) fn linux_hotkey_setup_action(
    enabled: Option<bool>,
    installed: bool,
    tracking_version: u32,
) -> LinuxHotkeySetupAction {
    if enabled == Some(false) {
        LinuxHotkeySetupAction::None
    } else if !installed {
        LinuxHotkeySetupAction::Install
    } else if tracking_version < LAUNCH_HOTKEY_TRACKING_VERSION {
        LinuxHotkeySetupAction::Refresh
    } else {
        LinuxHotkeySetupAction::None
    }
}

/// Pick a terminal emulator to launch jcode in on Linux. Honors `$TERMINAL`,
/// otherwise probes common emulators on `PATH`, falling back to `kitty`.
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_launch_terminal() -> String {
    if let Ok(t) = jcode_env::var("TERMINAL")
        && !t.trim().is_empty()
    {
        return t;
    }
    const CANDIDATES: [&str; 6] = [
        "kitty",
        "alacritty",
        "foot",
        "wezterm",
        "ghostty",
        "konsole",
    ];
    for cand in CANDIDATES {
        if binary_on_path(cand) {
            return cand.to_string();
        }
    }
    "kitty".to_string()
}

/// Whether `name` resolves to an executable on `$PATH`.
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn binary_on_path(name: &str) -> bool {
    let Some(paths) = jcode_env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file()
    })
}

/// Resolve the configured launch hotkeys into concrete Linux hotkeys, with each
/// directory sentinel expanded to a real path.
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn resolve_linux_hotkeys() -> Vec<linux_niri::NiriHotkey> {
    let config = load_launch_hotkeys_config();
    let (exe_path, last_dir, last_repo) = crate::launch_paths();
    let resolved =
        launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo);
    resolved
        .into_iter()
        .filter_map(|entry| {
            let chord = crate::keymap::KeyChord::parse(&entry.chord)?;
            let cwd = launch_hotkeys::resolve_target_dir(&entry.dir, &last_dir, &last_repo);
            Some(linux_niri::NiriHotkey {
                chord,
                dir: cwd.to_string_lossy().into_owned(),
                label: entry.label,
                self_dev: entry.args.iter().any(|a| a == "self-dev"),
            })
        })
        .collect()
}

/// Whether `chord` can be expressed as a binding for `comp` (used to filter
/// the startup notice down to hotkeys that would actually install).
#[cfg(target_os = "linux")]
pub(super) fn linux_chord_expressible(
    comp: linux_env::LinuxCompositor,
    chord: &keymap::KeyChord,
) -> bool {
    match comp {
        linux_env::LinuxCompositor::Niri => linux_niri::chord_to_niri_bind(chord).is_some(),
        linux_env::LinuxCompositor::Kde => linux_env::kde_shortcut(chord).is_some(),
        linux_env::LinuxCompositor::Gnome
        | linux_env::LinuxCompositor::Cinnamon
        | linux_env::LinuxCompositor::Mate
        | linux_env::LinuxCompositor::Xfce => linux_env::gnome_binding(chord).is_some(),
        _ => linux_env::xkb_key_name(&chord.key).is_some(),
    }
}

/// Read one dconf key's textual value. Empty string on any failure (missing
/// dconf, unset key, etc.).
#[cfg(target_os = "linux")]
fn dconf_read(path: &str) -> String {
    match jcode_env::command("dconf").args(["read", path]).output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => String::new(),
    }
}

/// List a dconf directory's children. Empty string on failure.
#[cfg(target_os = "linux")]
fn dconf_list(dir: &str) -> String {
    match jcode_env::command("dconf").args(["list", dir]).output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    }
}

/// Read GNOME's custom-keybindings list via dconf.
#[cfg(target_os = "linux")]
fn gnome_keybinding_list() -> String {
    dconf_read("/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings")
}

/// All `property value` lines from XFCE's keyboard-shortcuts channel. Empty
/// on failure (missing xfconf-query, not XFCE).
#[cfg(target_os = "linux")]
fn xfce_shortcut_commands_text() -> String {
    match jcode_env::command("xfconf-query")
        .args(["-c", "xfce4-keyboard-shortcuts", "-l", "-v"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => String::new(),
    }
}

/// Write one executable launch script per resolved hotkey to
/// `~/.jcode/hotkey/` and return the chord -> script binds. The scripts `cd`
/// into the target (with `$HOME` fallback for stale/dynamic dirs) and exec the
/// user's terminal running jcode, so compositor bind lines stay trivial.
#[cfg(target_os = "linux")]
fn write_linux_launch_scripts() -> Result<Vec<linux_env::ScriptBind>> {
    let hotkey_dir = mac_hotkey_support_dir()?;
    std::fs::create_dir_all(&hotkey_dir)?;

    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "jcode".to_string());
    let terminal = linux_launch_terminal();
    let last_dir = mac_hotkey_last_dir_file()?.to_string_lossy().into_owned();
    let last_repo = mac_hotkey_last_repo_file()?.to_string_lossy().into_owned();

    let config = load_launch_hotkeys_config();
    let resolved =
        launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo);

    let mut binds = Vec::with_capacity(resolved.len());
    for entry in resolved {
        let Some(chord) = keymap::KeyChord::parse(&entry.chord) else {
            continue;
        };
        let self_dev = entry.args.iter().any(|a| a == "self-dev");
        let exec = linux_env::terminal_exec_command(&terminal, &exe_path, &entry.chord, self_dev);
        let script_body = format!(
            "#!/bin/sh\n# Auto-generated by jcode setup-hotkey; re-run it to refresh.\n{cd}exec {exec}\n",
            cd = entry.cd_prefix,
        );
        let script_path = hotkey_dir.join(&entry.script_file_name);
        std::fs::write(&script_path, script_body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))?;
        }
        binds.push(linux_env::ScriptBind {
            chord,
            script: script_path.to_string_lossy().into_owned(),
            label: entry.label,
            self_dev,
        });
    }
    Ok(binds)
}

/// Timestamped backup matching the `.bak-jcode-*` convention, taken before
/// modifying a user's compositor config. Best-effort.
#[cfg(target_os = "linux")]
fn backup_compositor_config(config_path: &std::path::Path) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let file_name = config_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let backup = config_path.with_file_name(format!("{file_name}.bak-jcode-hotkeys-{ts}"));
    if let Err(err) = std::fs::copy(config_path, &backup) {
        jcode_logging::warn(&format!(
            "failed to back up compositor config before hotkey install: {err}"
        ));
    }
}

/// Build the TUI startup notice for the Linux launch hotkeys (or `None` when
/// there is nothing to show). Mirrors the macOS notice but renders Super-style
/// chords and covers every supported compositor (niri, Hyprland/omarchy, sway,
/// i3).
#[cfg(target_os = "linux")]
pub(super) fn linux_launch_hotkeys_notice(state: &SetupHintsState) -> Option<StartupHints> {
    let comp = detect_linux_compositor()?;
    let config = load_launch_hotkeys_config();
    if config.enabled == Some(false) {
        return None;
    }

    let hotkeys = resolve_linux_hotkeys();
    if hotkeys.is_empty() {
        return None;
    }

    let rows: Vec<LaunchHotkeyRow> = hotkeys
        .iter()
        .filter(|hk| linux_chord_expressible(comp, &hk.chord))
        .map(|hk| LaunchHotkeyRow {
            chord: hk.chord.canonical(),
            display: hk.chord.display_super(),
            label: hk.label.clone(),
            self_dev: hk.self_dev,
        })
        .collect();

    let lines = launch_hotkey_notice_lines(&rows, &state.launch_hotkey_usage, state.launch_count)?;

    // Installation and first launch both configure Linux bindings
    // automatically. If that best-effort setup failed, avoid showing a stale
    // instruction that asks the user to repeat setup manually.
    if !linux_hotkeys_installed(comp) {
        return None;
    }
    Some(StartupHints::with_status_and_display(
        "Launch hotkeys available".to_string(),
        "Launch hotkeys",
        compact_launch_hotkey_notice(&lines),
    ))
}
