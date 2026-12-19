// Purpose: Dispatch hotkey, launcher and configuration refresh requests to the selected platform.
// Invariants: Handle notification and listener modes separately from installation and propagate explicit setup failures.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_launcher.rs
// ├── crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/commands.rs
// └── crates/jcode-setup-hints/src/lib.rs
use super::*;
use cli_launch_hints::install_cli_launch_hints_notice;
#[cfg(target_os = "linux")]
use linux::{
    detect_linux_compositor, install_linux_launch_hotkeys, linux_chord_expressible,
    resolve_linux_hotkeys, uninstall_linux_launch_hotkeys,
};
#[cfg(target_os = "macos")]
use macos_install::{install_macos_hotkey_listener, uninstall_macos_hotkey_listener};
#[cfg(target_os = "macos")]
use macos_launcher::install_macos_app_launcher;
#[cfg(target_os = "macos")]
use macos_listener::run_macos_hotkey_listener;
#[cfg(target_os = "macos")]
use macos_terminal::{effective_macos_terminal, load_preferred_macos_terminal};
#[cfg(windows)]
use windows_listener::run_windows_hotkey_listener;
#[cfg(windows)]
use windows_setup::{
    create_windows_desktop_shortcut, run_setup_hotkey_windows, uninstall_windows_hotkey_listener,
};

/// Manual `jcode setup-hotkey` command.
///
/// Runs the full interactive setup flow regardless of launch count.
#[cfg_attr(
    target_os = "linux",
    allow(
        clippy::needless_return,
        reason = "explicit return ends a cfg-gated block"
    )
)]
pub fn run_setup_hotkey(
    _listen_macos_hotkey: bool,
    _listen_windows_hotkey: bool,
    _uninstall: bool,
    notify_cli_launch: Option<&str>,
) -> Result<()> {
    if let Some(source) = notify_cli_launch {
        cli_launch_hints::maybe_notify(source)?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        // The background listener (`--listen-macos-hotkey`) is intercepted earlier,
        // in `main()`, so it runs on the real main thread with a Core Foundation
        // run loop. If we somehow reach here with that flag (e.g. invoked directly),
        // honor it rather than running the interactive installer.
        if _listen_macos_hotkey {
            return run_macos_hotkey_listener();
        }
        if _uninstall {
            return uninstall_macos_hotkey_listener();
        }

        let mut state = SetupHintsState::load();
        let terminal = effective_macos_terminal();
        eprintln!("\x1b[1mjcode setup-hotkey\x1b[0m");
        eprintln!();
        eprintln!("  Preferred terminal: {}", terminal.label());
        eprintln!("  Installing a LaunchAgent with three system-wide jcode launch hotkeys.");
        eprintln!();

        match install_macos_hotkey_listener(Some(terminal)) {
            Ok(installed_terminal) => {
                state.hotkey_configured = true;
                state.hotkey_dismissed = true;
                state.hotkey_listener_version = HOTKEY_LISTENER_VERSION;
                state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
                state.save_best_effort();
                eprintln!(
                    "  \x1b[32m✓\x1b[0m Created launch hotkeys → {} + jcode",
                    installed_terminal.label()
                );
                eprintln!();
                eprintln!("  Press these anywhere, system-wide:");
                eprintln!("    \x1b[1mCmd+;\x1b[0m       new jcode in your home directory");
                eprintln!("    \x1b[1mCmd+'\x1b[0m       new jcode in your last project directory");
                eprintln!(
                    "    \x1b[1mCmd+Shift+'\x1b[0m new jcode self-dev session (last jcode repo)"
                );
                install_cli_launch_hints_notice();
                Ok(())
            }
            Err(e) => {
                eprintln!("  \x1b[31m✗\x1b[0m Failed: {}", e);
                anyhow::bail!("macOS hotkey setup failed: {}", e);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if _uninstall {
            return uninstall_linux_launch_hotkeys();
        }

        let mut state = SetupHintsState::load();
        eprintln!("\x1b[1mjcode setup-hotkey\x1b[0m");
        eprintln!();
        if let Some(comp) = detect_linux_compositor() {
            let hotkeys = resolve_linux_hotkeys();
            match install_linux_launch_hotkeys(comp) {
                Ok(changed) => {
                    if changed {
                        eprintln!(
                            "  \x1b[32m✓\x1b[0m Installed jcode launch hotkeys into your {} config.",
                            comp.name()
                        );
                    } else {
                        eprintln!(
                            "  \x1b[32m✓\x1b[0m jcode launch hotkeys already up to date in your {} config.",
                            comp.name()
                        );
                    }
                    state.hotkey_configured = true;
                    state.hotkey_dismissed = true;
                    state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
                    state.save_best_effort();
                    eprintln!();
                    eprintln!("  Press these anywhere, system-wide:");
                    for hk in &hotkeys {
                        if linux_chord_expressible(comp, &hk.chord) {
                            let suffix = if hk.self_dev { " [self-dev]" } else { "" };
                            eprintln!(
                                "    \x1b[1m{}\x1b[0m → {} ({}){}",
                                hk.chord.display_super(),
                                hk.label,
                                hk.dir,
                                suffix
                            );
                        }
                    }
                    install_cli_launch_hints_notice();
                    return Ok(());
                }
                Err(e) => {
                    eprintln!("  \x1b[31m✗\x1b[0m Failed: {}", e);
                    anyhow::bail!("{} hotkey setup failed: {}", comp.name(), e);
                }
            }
        }

        eprintln!(
            "Automatic global hotkey setup on Linux supports niri, Hyprland (omarchy), sway, i3, bspwm, GNOME, KDE Plasma, Cinnamon, MATE, and XFCE."
        );
        eprintln!("Your session does not appear to be one of these.");
        eprintln!();
        eprintln!("Add a keybinding in your desktop environment's keyboard settings instead.");
        return Ok(());
    }

    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        eprintln!("Global hotkey setup is currently only supported on Windows.");
        eprintln!();
        eprintln!("On Linux/macOS, add a keybinding in your desktop environment:");
        eprintln!("  - niri: bindings in ~/.config/niri/config.kdl");
        eprintln!("  - GNOME: Settings > Keyboard > Custom Shortcuts");
        eprintln!("  - KDE: System Settings > Shortcuts > Custom Shortcuts");
        eprintln!("  - macOS: Shortcuts.app or System Settings > Keyboard > Shortcuts");
        Ok(())
    }

    #[cfg(windows)]
    {
        if _listen_windows_hotkey {
            return run_windows_hotkey_listener();
        }
        if _uninstall {
            return uninstall_windows_hotkey_listener();
        }
        run_setup_hotkey_windows()
    }
}

/// Manual `jcode setup-launcher` command.
pub fn run_setup_launcher() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let mut state = SetupHintsState::load();
        eprintln!("\x1b[1mjcode setup-launcher\x1b[0m");
        eprintln!();

        let removed = macos_launcher::remove_legacy_macos_bundles();
        match install_macos_app_launcher() {
            Ok(broker_dir) => {
                state.desktop_shortcut_created = true;
                state.save_best_effort();
                for path in removed.into_iter().flatten() {
                    eprintln!(
                        "  \x1b[32m✓\x1b[0m Removed legacy launcher: {}",
                        path.display()
                    );
                }
                eprintln!(
                    "  \x1b[32m✓\x1b[0m Installed turn-notification helper: {}",
                    broker_dir.display()
                );
                eprintln!();
                eprintln!(
                    "  Launch Jcode from the Jcode Desktop app, a terminal, or the Cmd+; hotkey."
                );
                Ok(())
            }
            Err(e) => {
                eprintln!("  \x1b[31m✗\x1b[0m Failed: {}", e);
                anyhow::bail!("macOS launcher setup failed: {}", e);
            }
        }
    }

    #[cfg(windows)]
    {
        let mut state = SetupHintsState::load();
        eprintln!("\x1b[1mjcode setup-launcher\x1b[0m");
        eprintln!();
        match create_windows_desktop_shortcut(&mut state) {
            Ok(()) => {
                eprintln!("  \x1b[32m✓\x1b[0m Created desktop shortcut: jcode.lnk");
                return Ok(());
            }
            Err(e) => {
                eprintln!("  \x1b[31m✗\x1b[0m Failed: {}", e);
                anyhow::bail!("Windows launcher setup failed: {}", e);
            }
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        eprintln!("Launcher setup is currently only supported on macOS and Windows.");
        Ok(())
    }
}

/// Reinstall the launch hotkeys after the `[launch_hotkeys]` config changed
/// (e.g. auto-import baked a per-repo mapping).
///
/// Re-resolves config into platform launch bindings so new chords take effect
/// immediately. An explicit `enabled = false` remains an opt-out. Best-effort:
/// errors are logged, never propagated, so this is safe on the startup path.
pub fn reinstall_launch_hotkeys_after_config_change() {
    #[cfg(target_os = "macos")]
    {
        let state = SetupHintsState::load();
        if !state.hotkey_configured {
            return;
        }
        if load_launch_hotkeys_config().enabled == Some(false) {
            // Explicit opt-out: tear the LaunchAgent down instead of
            // rewriting it (issue #670).
            if let Err(err) = uninstall_macos_hotkey_listener() {
                jcode_logging::warn(&format!(
                    "failed to remove disabled macOS hotkey listener: {err}"
                ));
            }
            return;
        }
        let preferred = load_preferred_macos_terminal();
        match install_macos_hotkey_listener(preferred) {
            Ok(terminal) => jcode_logging::info(&format!(
                "Reinstalled launch hotkeys after config change for {}",
                terminal.label()
            )),
            Err(err) => jcode_logging::warn(&format!("failed to reinstall launch hotkeys: {err}")),
        }
    }

    #[cfg(windows)]
    {
        windows_setup::reinstall_windows_launch_hotkeys();
    }

    #[cfg(target_os = "linux")]
    {
        let Some(comp) = detect_linux_compositor() else {
            return;
        };
        if load_launch_hotkeys_config().enabled == Some(false) {
            return;
        }
        match install_linux_launch_hotkeys(comp) {
            Ok(true) => jcode_logging::info(&format!(
                "Refreshed {} launch hotkeys after config change",
                comp.name()
            )),
            Ok(false) => {}
            Err(err) => jcode_logging::warn(&format!(
                "failed to refresh {} launch hotkeys: {err}",
                comp.name()
            )),
        }
    }
}
