// Purpose: Write executable launch scripts, the registration plan and a LaunchAgent and handle listener migrations.
// Invariants: Respect disabled settings, keep plan paths aligned with generated scripts and update versions after success.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: launchctl [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// └── crates/jcode-setup-hints/src/startup.rs
use super::*;
#[cfg(target_os = "macos")]
use anyhow::Context;
#[cfg(target_os = "macos")]
use macos_terminal::launch_script_for_macos_terminal;
#[cfg(target_os = "macos")]
use macos_terminal::load_preferred_macos_terminal;
#[cfg(target_os = "macos")]
use macos_terminal::save_preferred_macos_terminal;
#[cfg(target_os = "macos")]
use macos_terminal::{MacTerminalKind, effective_macos_terminal};
/// JSON file mapping each registered chord to the launch script the listener
/// should run. Written by the installer from the resolved config, read by the
/// launchd listener so it never re-parses config at fire time.
#[cfg(any(test, target_os = "macos"))]
fn mac_hotkey_plan_file() -> Result<PathBuf> {
    Ok(mac_hotkey_support_dir()?.join("plan.json"))
}

#[cfg(target_os = "macos")]
fn mac_hotkey_launch_agent_path() -> Result<PathBuf> {
    let home = jcode_env::home_dir().context("Could not find home directory")?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join("com.jcode.hotkey.plist"))
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn mac_hotkey_launch_agent_plist(
    exe: &str,
    stdout_path: &str,
    stderr_path: &str,
    terminal: &str,
) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.jcode.hotkey</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>setup-hotkey</string>
        <string>--listen-macos-hotkey</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
    <key>StandardOutPath</key>
    <string>{stdout_path}</string>
    <key>StandardErrorPath</key>
    <string>{stderr_path}</string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>JCODE_PREFERRED_TERMINAL</key>
        <string>{terminal}</string>
    </dict>
</dict>
</plist>
"#,
    )
}

/// Launch a new jcode window in the user's preferred macOS terminal, passing
/// `extra_args` (e.g. `["--resume", "<session-id>"]`) to the jcode invocation.
///
/// This reuses the same terminal detection as the global Cmd+; hotkey, but
/// deliberately avoids AppleScript automation: callers like the menu bar
/// helper run as background processes that cannot present the "control
/// Terminal" TCC prompt, so `osascript` would fail. Terminals that support
/// `open -na <App> --args ...` are launched directly; for the rest we write
/// the launch command to an executable `.command` file and `open` it, which
/// Terminal/iTerm run in a new window without any automation permission.
#[cfg(target_os = "macos")]
pub fn launch_jcode_in_macos_terminal(extra_args: &[String]) -> Result<()> {
    let terminal = effective_macos_terminal();
    let exe = std::env::current_exe()?;
    let exe_path = exe.to_string_lossy().into_owned();
    let shell_command = macos_terminal::paused_jcode_shell_command_with_args(&exe_path, extra_args);

    let command = match macos_terminal::no_automation_launch(terminal, &shell_command) {
        macos_terminal::NoAutomationLaunch::Shell(command) => command,
        macos_terminal::NoAutomationLaunch::CommandFile { app } => {
            let dir = storage::jcode_dir()?.join("launcher");
            std::fs::create_dir_all(&dir)?;
            let script_path = dir.join("open_session.command");
            std::fs::write(
                &script_path,
                format!("#!/bin/bash\nclear\n{shell_command}\n"),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))?;
            }
            let target =
                macos_terminal::escape_shell_single_quotes(script_path.to_string_lossy().as_ref());
            match app {
                Some(app) => format!("/usr/bin/open -a {app} '{target}'"),
                None => format!("/usr/bin/open '{target}'"),
            }
        }
    };

    let status = jcode_env::command("sh")
        .arg("-c")
        .arg(&command)
        .status()
        .context("failed to launch terminal for jcode")?;
    if !status.success() {
        anyhow::bail!(
            "terminal launch command exited with status {:?}",
            status.code()
        );
    }
    Ok(())
}

/// Write one launch script per resolved hotkey into `hotkey_dir`, mark them
/// executable, and return the chord -> script plan the listener will register.
///
/// Extracted from [`install_macos_hotkey_listener`] so the script set + plan can
/// be verified in tests without invoking `launchctl`.
#[cfg(target_os = "macos")]
pub(super) fn write_hotkey_launch_scripts(
    hotkey_dir: &std::path::Path,
    terminal: MacTerminalKind,
    exe_path: &str,
    resolved: &[launch_hotkeys::ResolvedLaunchHotkey],
) -> Result<Vec<launch_hotkeys::PlanEntry>> {
    let mut plan = Vec::with_capacity(resolved.len());
    for entry in resolved {
        let shell_command = launch_hotkeys::shell_command_for(entry, exe_path);
        let script_path = hotkey_dir.join(&entry.script_file_name);
        std::fs::write(
            &script_path,
            launch_script_for_macos_terminal(terminal, &shell_command),
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))?;
        }
        plan.push(launch_hotkeys::PlanEntry {
            chord: entry.chord.clone(),
            script: script_path.to_string_lossy().into_owned(),
        });
    }
    Ok(plan)
}

#[cfg(target_os = "macos")]
pub(super) fn install_macos_hotkey_listener(
    preferred_terminal: Option<MacTerminalKind>,
) -> Result<MacTerminalKind> {
    let terminal = preferred_terminal.unwrap_or_else(effective_macos_terminal);
    let hotkey_dir = mac_hotkey_support_dir()?;
    std::fs::create_dir_all(&hotkey_dir)?;

    let exe = std::env::current_exe()?;
    let exe_path = exe.to_string_lossy().into_owned();

    let last_dir_file = mac_hotkey_last_dir_file()?;
    let last_repo_file = mac_hotkey_last_repo_file()?;

    // Resolve the chord -> directory layout from config (empty config -> the
    // three built-in hotkeys), write one launch script per entry, and persist a
    // plan.json the listener registers from.
    let config = load_launch_hotkeys_config();
    let resolved = launch_hotkeys::resolve_launch_hotkeys(
        &config,
        &exe_path,
        &last_dir_file.to_string_lossy(),
        &last_repo_file.to_string_lossy(),
    );
    let plan = write_hotkey_launch_scripts(&hotkey_dir, terminal, &exe_path, &resolved)?;
    std::fs::write(
        mac_hotkey_plan_file()?,
        serde_json::to_string_pretty(&plan)?,
    )?;

    let plist_path = mac_hotkey_launch_agent_path()?;
    if let Some(parent) = plist_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let stdout_path = hotkey_dir.join("mac_hotkey.out.log");
    let stderr_path = hotkey_dir.join("mac_hotkey.err.log");
    let plist = mac_hotkey_launch_agent_plist(
        &exe_path,
        &stdout_path.to_string_lossy(),
        &stderr_path.to_string_lossy(),
        terminal.cli_value(),
    );
    std::fs::write(&plist_path, plist)?;

    save_preferred_macos_terminal(terminal)?;

    let _unload = jcode_env::command("launchctl")
        .args(["unload", plist_path.to_string_lossy().as_ref()])
        .status();
    let status = jcode_env::command("launchctl")
        .args(["load", "-w", plist_path.to_string_lossy().as_ref()])
        .status()
        .context("failed to load jcode LaunchAgent")?;
    if !status.success() {
        anyhow::bail!("launchctl load failed with exit code {:?}", status.code());
    }

    Ok(terminal)
}

/// Decide what macOS hotkey listener action a launch should take, given the
/// persisted setup state. Extracted as a pure function so the upgrade/install
/// gating can be unit-tested without touching launchd.
#[cfg(any(test, target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacHotkeyAction {
    /// First-time install (never configured, never dismissed).
    Install,
    /// Reinstall because the configured listener predates the current version.
    Migrate,
    /// Config opted out (`[launch_hotkeys] enabled = false`): unload and
    /// remove any installed LaunchAgent instead of (re)installing it.
    Disable,
    /// Nothing to do.
    None,
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn mac_hotkey_action_for_state(
    state: &SetupHintsState,
    hotkeys_enabled: Option<bool>,
) -> MacHotkeyAction {
    // `enabled = false` must win on macOS too, not just Linux/Windows
    // (issue #670): otherwise the LaunchAgent keeps the chord registered
    // until the user manually runs `launchctl unload`.
    if hotkeys_enabled == Some(false) {
        return MacHotkeyAction::Disable;
    }
    if !state.hotkey_configured && !state.hotkey_dismissed {
        MacHotkeyAction::Install
    } else if state.hotkey_configured && state.hotkey_listener_version < HOTKEY_LISTENER_VERSION {
        MacHotkeyAction::Migrate
    } else {
        MacHotkeyAction::None
    }
}

/// Unload and remove the hotkey LaunchAgent when the user disabled launch
/// hotkeys in config (`[launch_hotkeys] enabled = false`, issue #670).
/// Idempotent: a missing plist is treated as already-uninstalled.
#[cfg(target_os = "macos")]
pub(super) fn uninstall_macos_hotkey_listener() -> Result<()> {
    let plist_path = mac_hotkey_launch_agent_path()?;
    if !plist_path.exists() {
        return Ok(());
    }
    let _unload = jcode_env::command("launchctl")
        .args(["unload", plist_path.to_string_lossy().as_ref()])
        .status();
    std::fs::remove_file(&plist_path).context("failed to remove jcode hotkey LaunchAgent plist")?;
    jcode_logging::info("Removed macOS launch-hotkey LaunchAgent (launch_hotkeys.enabled = false)");
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn auto_install_macos_hotkey_listener(state: &mut SetupHintsState) -> Result<()> {
    let terminal = install_macos_hotkey_listener(None)?;
    state.hotkey_configured = true;
    state.hotkey_dismissed = true;
    state.hotkey_listener_version = HOTKEY_LISTENER_VERSION;
    state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
    state.save()?;
    jcode_logging::info(&format!(
        "Installed macOS Cmd+; hotkey listener for {}",
        terminal.label()
    ));
    Ok(())
}

/// Reinstall the macOS hotkey LaunchAgent for an already-configured user after
/// an update that changed the listener implementation.
///
/// The LaunchAgent pins the binary path captured at setup time and the listener
/// process keeps running the old code until reloaded. Reinstalling re-points it
/// at the current binary and restarts it so the fixed listener takes effect
/// without the user re-running setup. The user's previously chosen terminal is
/// preserved.
#[cfg(target_os = "macos")]
pub(super) fn migrate_macos_hotkey_listener(state: &mut SetupHintsState) -> Result<()> {
    let preferred = load_preferred_macos_terminal();
    let terminal = install_macos_hotkey_listener(preferred)?;
    state.hotkey_listener_version = HOTKEY_LISTENER_VERSION;
    state.launch_hotkey_tracking_version = LAUNCH_HOTKEY_TRACKING_VERSION;
    state.save()?;
    jcode_logging::info(&format!(
        "Migrated macOS Cmd+; hotkey listener to v{} for {}",
        HOTKEY_LISTENER_VERSION,
        terminal.label()
    ));
    Ok(())
}
