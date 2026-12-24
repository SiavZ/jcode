// Purpose: Choose platform migrations, launcher maintenance and startup notices for interactive sessions.
// Invariants: Require terminal input and error output, honor opt-outs and record successful migrations only.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/startup.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_launcher.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/startup.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// └── crates/jcode-setup-hints/src/setup_hints_tests/launch_agent.rs
use super::*;
#[cfg(target_os = "linux")]
use linux::{
    LinuxHotkeySetupAction, detect_linux_compositor, install_linux_launch_hotkeys,
    linux_hotkey_setup_action, linux_hotkeys_installed, linux_launch_hotkeys_notice,
};
#[cfg(target_os = "macos")]
use macos_install::{
    auto_install_macos_hotkey_listener, mac_hotkey_action_for_state, migrate_macos_hotkey_listener,
    uninstall_macos_hotkey_listener,
};
#[cfg(any(test, target_os = "macos"))]
use macos_launcher::{install_macos_app_launcher, should_refresh_macos_app_launcher};
#[cfg(any(test, target_os = "macos"))]
use macos_terminal::effective_macos_terminal;
#[cfg(target_os = "macos")]
use notices::{macos_launch_hotkeys_notice, nudge_macos_ghostty};
use std::io::{self, IsTerminal};
/// Leave stdin exclusively to onboarding. Optional Windows setup is discoverable
/// after the first launches without running installers or interrupting login.
#[cfg(any(test, windows))]
pub(super) fn windows_optional_setup_notice(state: &SetupHintsState) -> Option<StartupHints> {
    (state.launch_count == 3
        && !state.hotkey_configured
        && !state.hotkey_dismissed
        && state.nudge_budget_remaining())
    .then(|| {
        StartupHints::with_status_and_display(
            "Optional: jcode setup-hotkey".into(),
            "Launch hotkeys",
            "To set up a global launch shortcut, run `jcode setup-hotkey`.".into(),
        )
    })
}

pub(super) fn startup_hints_for_launch(_state: &SetupHintsState) -> Option<StartupHints> {
    #[cfg(any(test, target_os = "macos"))]
    let spawn_notice = if !_state.hotkey_configured || _state.startup_spawn_hint_dismissed {
        None
    } else {
        Some(format!(
            "Cmd+; launches a new jcode in your home directory from anywhere, system-wide (opens in {}). Cmd+' reopens your last project; Cmd+Shift+' opens a self-dev session.",
            effective_macos_terminal().label()
        ))
    };
    #[cfg(not(any(test, target_os = "macos")))]
    let spawn_notice: Option<String> = None;

    spawn_notice.map(StartupHints::with_spawn_notice)
}

/// The hotkey LaunchAgent is one per OS user. A test session, or a jcode with
/// a private home, must not replace or remove the agent of the user's own jcode.
#[cfg(target_os = "macos")]
pub(super) fn refresh_macos_hotkey_listener(state: &mut SetupHintsState) {
    if jcode_storage::running_with_sandboxed_home()
        || jcode_env::var_os("JCODE_TEST_SESSION").is_some()
    {
        return;
    }
    match mac_hotkey_action_for_state(state, load_launch_hotkeys_config().enabled) {
        MacHotkeyAction::Install => {
            if let Err(err) = auto_install_macos_hotkey_listener(state) {
                jcode_logging::warn(&format!(
                    "failed to auto-install macOS Cmd+; hotkey listener: {err}"
                ));
            }
        }
        MacHotkeyAction::Migrate => {
            // Already-configured user on an older listener: reinstall so the
            // updated listener (and current binary path) takes effect on
            // update without requiring them to re-run setup.
            if let Err(err) = migrate_macos_hotkey_listener(state) {
                jcode_logging::warn(&format!(
                    "failed to migrate macOS Cmd+; hotkey listener: {err}"
                ));
            }
        }
        MacHotkeyAction::Disable => {
            if let Err(err) = uninstall_macos_hotkey_listener() {
                jcode_logging::warn(&format!(
                    "failed to remove disabled macOS hotkey listener: {err}"
                ));
            }
        }
        MacHotkeyAction::None => {}
    }
}

/// Main entry point: check if we should show setup hints.
///
/// Called early in startup, before the TUI is initialized.
/// Returns optional structured startup hints for the TUI.
///
/// - Windows: Optional hotkey setup is a passive notice, never a startup prompt.
/// - macOS: On every 3rd launch, can suggest Ghostty and optionally hand off
///   to AI-guided setup by returning a prebuilt prompt.
pub fn maybe_show_setup_hints() -> Option<StartupHints> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return None;
    }

    let mut state = SetupHintsState::load();
    state.launch_count += 1;
    state.save_best_effort();

    #[cfg(any(test, target_os = "macos"))]
    {
        if should_refresh_macos_app_launcher(&state) {
            let _shortcut = create_desktop_shortcut(&mut state);
        }
    }

    #[cfg(target_os = "macos")]
    refresh_macos_hotkey_listener(&mut state);

    #[cfg(target_os = "linux")]
    {
        if let Some(comp) = detect_linux_compositor() {
            let action = linux_hotkey_setup_action(
                load_launch_hotkeys_config().enabled,
                linux_hotkeys_installed(comp),
                state.launch_hotkey_tracking_version,
            );

            if action != LinuxHotkeySetupAction::None {
                match install_linux_launch_hotkeys(comp) {
                    Ok(_) => {
                        state.hotkey_configured = true;
                        state.hotkey_dismissed = true;
                        state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
                        state.save_best_effort();
                        if action == LinuxHotkeySetupAction::Install {
                            jcode_logging::info(&format!(
                                "Automatically installed {} launch hotkeys on first launch",
                                comp.name()
                            ));
                        } else {
                            jcode_logging::info(&format!(
                                "Migrated {} launch hotkeys to usage tracking v{}",
                                comp.name(),
                                LAUNCH_HOTKEY_TRACKING_VERSION
                            ));
                        }
                    }
                    Err(err) => jcode_logging::warn(&format!(
                        "failed to automatically configure {} launch hotkeys: {err}",
                        comp.name()
                    )),
                }
            }
        }
    }

    #[cfg(windows)]
    {
        if state.hotkey_configured
            && state.launch_hotkey_tracking_version < LAUNCH_HOTKEY_TRACKING_VERSION
        {
            match windows_setup::refresh_windows_launch_hotkeys() {
                Ok(()) => {
                    state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
                    state.save_best_effort();
                    jcode_logging::info("Migrated Windows launch hotkeys to usage tracking");
                }
                Err(err) => jcode_logging::warn(&format!(
                    "failed to migrate Windows launch hotkeys to usage tracking: {err}"
                )),
            }
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if !state.desktop_shortcut_created {
            let _shortcut = create_desktop_shortcut(&mut state);
        }
    }

    // On Windows, desktop shortcut creation shells out to PowerShell/COM and can
    // take tens of seconds or hang in some Windows Terminal/WSL launch contexts.
    // Do not run it on the critical startup path. Users can still run
    // `jcode setup-launcher` explicitly.

    let startup_hints = startup_hints_for_launch(&state);

    #[cfg(target_os = "macos")]
    let startup_hints = startup_hints.or_else(|| macos_launch_hotkeys_notice(&state));

    #[cfg(target_os = "macos")]
    {
        if !state.launch_count.is_multiple_of(3) {
            return startup_hints;
        }

        if !state.mac_ghostty_guided
            && !state.mac_ghostty_dismissed
            && state.nudge_budget_remaining()
        {
            state.record_nudge_shown();
            // Prefer any earlier-launch hint (alignment/welcome) if present so we
            // do not clobber it; otherwise surface the Terminal.app notice.
            if startup_hints.is_some() {
                // Still mark the nudge as handled so it is only ever shown once.
                let _notice = nudge_macos_ghostty(&mut state);
                return startup_hints;
            }
            return nudge_macos_ghostty(&mut state);
        }

        startup_hints
    }

    #[cfg(windows)]
    {
        let startup_hints =
            startup_hints.or_else(|| windows_setup::windows_launch_hotkeys_notice(&state));
        return startup_hints.or_else(|| windows_optional_setup_notice(&state));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        startup_hints.or_else(|| {
            #[cfg(target_os = "linux")]
            {
                linux_launch_hotkeys_notice(&state)
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        })
    }
}

/// Create a desktop shortcut/launcher for jcode.
///
/// - macOS: installs the hidden notification helper and removes the legacy
///   CLI launcher bundles. Jcode Desktop is the only macOS app launcher.
/// - Windows uses [`windows_setup::create_windows_desktop_shortcut`] via
///   `jcode setup-launcher` instead (PowerShell/COM is too slow for the
///   startup path).
#[cfg(any(test, not(windows)))]
fn create_desktop_shortcut(state: &mut SetupHintsState) -> Result<()> {
    #[cfg(any(test, target_os = "macos"))]
    {
        let broker_dir = install_macos_app_launcher()?;

        state.desktop_shortcut_created = true;
        state.save_best_effort();

        jcode_logging::info(&format!(
            "Installed macOS notification helper: {}",
            broker_dir.display()
        ));
    }

    #[cfg(not(any(test, target_os = "macos")))]
    {
        state.desktop_shortcut_created = true;
        state.save_best_effort();
    }

    Ok(())
}
