// Purpose: Build temporary state files, sample launch plans, conflict snapshots and notice rows.
// Invariants: Keep backup and primary data distinct and confine executable script checks to macOS.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/keymap/source.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// └── external: tempfile [test]
use super::*;
use crate::keymap::source::{DiscoveredBinding, KeySource};
use crate::keymap::{KeyChord, KeymapSnapshot};
use launch_hotkeys::ResolvedLaunchHotkey;

pub(super) fn snapshot(bindings: Vec<DiscoveredBinding>) -> KeymapSnapshot {
    KeymapSnapshot {
        version: 1,
        captured_at: "0".to_string(),
        os: "macos".to_string(),
        terminal: "Ghostty".to_string(),
        terminal_version: "1.3.1".to_string(),
        bindings,
    }
}
pub(super) fn term(keys: &str, action: &str) -> DiscoveredBinding {
    DiscoveredBinding {
        chord: KeyChord::parse(keys).unwrap(),
        source: KeySource::Terminal,
        action: action.to_string(),
        raw: format!("{keys}={action}"),
        tool: String::new(),
    }
}

pub(super) fn row(chord: &str, label: &str, self_dev: bool) -> LaunchHotkeyRow {
    LaunchHotkeyRow {
        chord: chord.to_string(),
        display: keymap::KeyChord::parse(chord)
            .map(|c| c.display_symbols())
            .unwrap_or_else(|| chord.to_string()),
        label: label.to_string(),
        self_dev,
    }
}

pub(super) fn default_hotkeys() -> Vec<ResolvedLaunchHotkey> {
    launch_hotkeys::resolve_launch_hotkeys(
        &jcode_config_types::LaunchHotkeysConfig::default(),
        "/usr/local/bin/jcode",
        "/home/u/.jcode/hotkey/last_dir",
        "/home/u/.jcode/hotkey/last_repo",
    )
}

pub(super) fn repo_hotkeys() -> Vec<ResolvedLaunchHotkey> {
    // A config-baked per-repo hotkey opens a fixed directory.
    let config = jcode_config_types::LaunchHotkeysConfig {
        enabled: Some(true),
        imported: true,
        entries: vec![jcode_config_types::LaunchHotkeyEntry {
            chord: "cmd+[".to_string(),
            dir: "/Users/jeremy/jcode-github".to_string(),
            label: "jcode-github".to_string(),
            self_dev: false,
        }],
    };
    launch_hotkeys::resolve_launch_hotkeys(
        &config,
        "/usr/local/bin/jcode",
        "/home/u/.jcode/hotkey/last_dir",
        "/home/u/.jcode/hotkey/last_repo",
    )
}
#[cfg(target_os = "macos")]
pub(super) fn install_plan(
    path: &std::path::Path,
    resolved: &[ResolvedLaunchHotkey],
) -> Vec<launch_hotkeys::PlanEntry> {
    macos_install::write_hotkey_launch_scripts(
        path,
        MacTerminalKind::Ghostty,
        "/usr/local/bin/jcode",
        resolved,
    )
    .expect("scripts should write")
}

pub(super) fn super_rows() -> Vec<LaunchHotkeyRow> {
    vec![
        LaunchHotkeyRow {
            display: "Super+;".to_string(),
            ..row("super+;", "jcode", false)
        },
        LaunchHotkeyRow {
            display: "Super+'".to_string(),
            ..row("super+'", "home", false)
        },
    ]
}

pub(super) fn project_rows() -> Vec<LaunchHotkeyRow> {
    vec![
        row("cmd+;", "home", false),
        row("cmd+'", "last project", false),
    ]
}

pub(super) fn default_rows() -> Vec<LaunchHotkeyRow> {
    vec![
        row("cmd+;", "home", false),
        row("cmd+'", "last project", false),
        row("cmd+shift+'", "self-dev", true),
    ]
}

pub(super) fn launch_plist() -> String {
    mac_hotkey_launch_agent_plist(
        "/Applications/Jcode.app/Contents/MacOS/jcode",
        "/tmp/jcode-hotkey.out.log",
        "/tmp/jcode-hotkey.err.log",
        "ghostty",
    )
}

pub(super) fn modern_terminals() -> [MacTerminalKind; 7] {
    [
        MacTerminalKind::Ghostty,
        MacTerminalKind::Iterm2,
        MacTerminalKind::WezTerm,
        MacTerminalKind::Warp,
        MacTerminalKind::Alacritty,
        MacTerminalKind::Vscode,
        MacTerminalKind::Unknown,
    ]
}

#[cfg(target_os = "macos")]
pub(super) fn spawn_message() -> String {
    let state = SetupHintsState {
        launch_count: 2,
        hotkey_configured: true,
        startup_spawn_hint_dismissed: false,
        ..SetupHintsState::default()
    };

    let hints = startup_hints_for_launch(&state).expect("expected startup hint");
    let (_, message) = hints.display_message.expect("expected display message");
    message
}
pub(super) fn installed(version: u32) -> SetupHintsState {
    SetupHintsState {
        hotkey_configured: true,
        hotkey_dismissed: true,
        hotkey_listener_version: version,
        ..SetupHintsState::default()
    }
}
pub(super) fn load_files(primary: Option<&[u8]>, backup: Option<&str>) -> SetupHintsState {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("setup_hints.json");
    let bak = dir.path().join("setup_hints.bak");
    if let Some(bytes) = primary {
        std::fs::write(&path, bytes).unwrap();
    }
    if let Some(json) = backup {
        std::fs::write(&bak, json).unwrap();
    }
    SetupHintsState::load_from(&path)
}

pub(super) fn assert_first_conflict(
    cfg: &jcode_config_types::KeybindingsConfig,
    conflicting: &KeymapSnapshot,
    state: &mut SetupHintsState,
) {
    let (hint, changed) = keymap_conflict_hint_for(cfg, conflicting, state);
    assert!(hint.is_some(), "should warn on first conflict");
    assert!(changed, "state signature should be recorded");
    let (title, body) = hint.unwrap().display_message.unwrap();
    assert_eq!(title, "Keybindings");
    assert!(body.contains("keybindings.model_switch_next"));
    assert!(!state.keymap_conflict_signature.is_empty());
}
#[cfg(target_os = "macos")]
pub(super) fn assert_spawn_shortcuts(message: &str) {
    // The notice should make clear the hotkey works globally, not just inside jcode.
    assert!(message.contains("system-wide"));
    // All three launch hotkeys should be mentioned.
    assert!(message.contains("Cmd+'"));
    assert!(message.contains("Cmd+Shift+'"));
}

#[cfg(target_os = "macos")]
pub(super) fn executable_scripts(plan: &[launch_hotkeys::PlanEntry]) {
    use std::os::unix::fs::PermissionsExt;
    // One plan entry per resolved hotkey, each pointing at an executable bash
    // script that exists on disk.
    for entry in plan {
        let path = std::path::Path::new(&entry.script);
        let body = std::fs::read_to_string(path).expect("script exists");
        assert!(body.starts_with("#!/bin/bash"));
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "script should be executable");
    }
}

pub(super) fn check_default_commands(resolved: &[ResolvedLaunchHotkey]) {
    // Home launch passes no extra subcommand; self-dev passes `self-dev`.
    let home = launch_hotkeys::shell_command_for(&resolved[0], "/usr/local/bin/jcode");
    assert!(home.starts_with("cd \"$HOME\"; "));
    assert!(!home.contains("self-dev"));

    let last_dir = launch_hotkeys::shell_command_for(&resolved[1], "/usr/local/bin/jcode");
    assert!(last_dir.contains("cat '/home/u/.jcode/hotkey/last_dir'"));
    assert!(last_dir.contains("cd \"$HOME\""));

    let selfdev = launch_hotkeys::shell_command_for(&resolved[2], "/usr/local/bin/jcode");
    assert!(selfdev.contains("cat '/home/u/.jcode/hotkey/last_repo'"));
    assert!(selfdev.contains("'/usr/local/bin/jcode' 'self-dev';"));
}
