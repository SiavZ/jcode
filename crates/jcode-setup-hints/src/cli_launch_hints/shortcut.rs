// Purpose: Resolve an enabled primary launch shortcut and its platform display label for CLI reminders.
// Invariants: Skip self-dev entries and suppress hints when activation cannot be established.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/cli_launch_hints/shortcut.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// └── crates/jcode-setup-hints/src/windows_bindings.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/cli_launch_hints/shortcut.rs
// └── crates/jcode-setup-hints/src/cli_launch_hints.rs
#[cfg(any(target_os = "macos", windows))]
use crate::SetupHintsState;
#[cfg(target_os = "linux")]
use crate::linux::{
    detect_linux_compositor, linux_chord_expressible, linux_hotkeys_installed,
    resolve_linux_hotkeys,
};
use crate::load_launch_hotkeys_config;
#[cfg(target_os = "macos")]
use crate::{keymap, launch_hotkeys};
/// Return the installed primary global launch shortcut as `(canonical, display)`.
/// A reminder is suppressed unless the shortcut is known to be active.
pub(crate) fn active_primary_launch_hotkey() -> Option<(String, String)> {
    let config = load_launch_hotkeys_config();
    if config.enabled == Some(false) {
        return None;
    }

    #[cfg(target_os = "macos")]
    {
        let state = SetupHintsState::load();
        if !state.hotkey_configured {
            return None;
        }
        let (exe_path, last_dir, last_repo) = crate::launch_paths();
        return launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo)
            .into_iter()
            .find(|entry| !entry.args.iter().any(|arg| arg == "self-dev"))
            .map(|entry| {
                let display = keymap::KeyChord::parse(&entry.chord)
                    .map(|chord| chord.display_symbols())
                    .unwrap_or_else(|| entry.chord.clone());
                (entry.chord, display)
            });
    }

    #[cfg(target_os = "linux")]
    {
        let comp = detect_linux_compositor()?;
        if !linux_hotkeys_installed(comp) {
            return None;
        }
        return resolve_linux_hotkeys()
            .into_iter()
            .find(|entry| !entry.self_dev && linux_chord_expressible(comp, &entry.chord))
            .map(|entry| (entry.chord.canonical(), entry.chord.display_super()));
    }

    #[cfg(windows)]
    {
        if !SetupHintsState::load().hotkey_configured {
            return None;
        }
        return crate::windows_bindings::primary_hotkey_display();
    }

    #[allow(unreachable_code)]
    None
}
