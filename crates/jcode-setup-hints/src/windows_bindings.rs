// Purpose: Resolve Windows defaults, Copilot entries and the primary shortcut label.
// Invariants: Respect explicit disablement and distinguish native Windows modifiers from portable Cmd bindings.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// └── crates/jcode-setup-hints/src/windows_hotkeys.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints/shortcut.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// └── crates/jcode-setup-hints/src/windows_setup/tests.rs
use crate::windows_hotkeys::{self, WindowsHotkey};
use jcode_config_types::{LaunchHotkeyEntry, LaunchHotkeysConfig};
/// Resolve the `[launch_hotkeys]` config into Windows listener entries.
/// Empty config keeps the shared macOS/Linux launch layout (mapped to Alt on
/// Windows) and adds the native Copilot-key chord (Win+Shift+F23).
pub(super) fn resolve_windows_hotkeys() -> Vec<WindowsHotkey> {
    let config = effective_windows_launch_hotkeys_config();
    if config.enabled == Some(false) {
        return Vec::new();
    }
    let (exe_path, last_dir, last_repo) = crate::launch_paths();
    crate::launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo)
        .into_iter()
        .filter_map(|entry| {
            let chord = crate::keymap::KeyChord::parse(&entry.chord)?;
            let win_modifier = windows_hotkeys::raw_chord_uses_win_modifier(&entry.chord);
            Some(WindowsHotkey {
                chord,
                win_modifier,
                dir: entry.dir,
                self_dev: entry.args.iter().any(|a| a == "self-dev"),
                label: entry.label,
            })
        })
        .collect()
}

pub(super) fn primary_hotkey_display() -> Option<(String, String)> {
    resolve_windows_hotkeys()
        .into_iter()
        .find(|entry| !entry.self_dev && windows_hotkeys::hotkey_to_win32(entry).is_some())
        .map(|entry| {
            (
                entry.chord.canonical(),
                windows_hotkeys::display_windows_hotkey(&entry),
            )
        })
}

pub(super) fn default_windows_launch_entries() -> Vec<LaunchHotkeyEntry> {
    let mut entries = crate::launch_hotkeys::default_launch_entries();
    entries.push(LaunchHotkeyEntry {
        chord: "win+shift+f23".to_string(),
        dir: "$HOME".to_string(),
        label: "home".to_string(),
        self_dev: false,
    });
    entries
}
pub(super) fn effective_windows_launch_hotkeys_config() -> LaunchHotkeysConfig {
    let mut config = super::load_launch_hotkeys_config();
    if config.entries.is_empty() {
        config.entries = default_windows_launch_entries();
    }
    config
}
