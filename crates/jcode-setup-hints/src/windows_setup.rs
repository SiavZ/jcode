// Purpose: Manage startup and desktop shortcuts, optional terminal installation and listener cleanup.
// Invariants: Preserve user choices and exclude the current process when retiring stale listeners.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-setup-hints/src/windows_hotkeys.rs
// ├── crates/jcode-setup-hints/src/windows_setup/tests.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: Windows-shell [runtime]
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// └── crates/jcode-setup-hints/src/windows_setup/tests.rs
use super::{SetupHintsState, StartupHints};
use crate::windows_hotkeys;
use anyhow::{Context, Result};
use jcode_core::{terminal_eprint as eprint, terminal_eprintln as eprintln};
use jcode_storage as storage;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::notices::{LaunchHotkeyRow, compact_launch_hotkey_notice, launch_hotkey_notice_lines};
#[cfg(test)]
use super::windows_bindings::default_windows_launch_entries;
use super::windows_bindings::{effective_windows_launch_hotkeys_config, resolve_windows_hotkeys};
/// Read a single-character choice from the user.
#[cfg(windows)]
fn read_choice() -> String {
    let mut input = String::new();
    let _ = io::stdin().read_line(&mut input);
    input.trim().to_lowercase()
}

fn detect_terminal() -> &'static str {
    if jcode_env::var("WT_SESSION").is_ok() {
        "windows-terminal"
    } else if jcode_env::var("WEZTERM_EXECUTABLE").is_ok() || jcode_env::var("WEZTERM_PANE").is_ok()
    {
        "wezterm"
    } else if jcode_env::var("ALACRITTY_WINDOW_ID").is_ok() {
        "alacritty"
    } else {
        "unknown"
    }
}

fn is_alacritty_installed() -> bool {
    jcode_env::command("where")
        .arg("alacritty")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_winget_available() -> bool {
    jcode_env::command("where")
        .arg("winget")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(super) fn find_alacritty_path() -> Option<String> {
    let candidates = [
        r"C:\Program Files\Alacritty\alacritty.exe",
        r"C:\Program Files (x86)\Alacritty\alacritty.exe",
    ];
    for c in &candidates {
        if std::path::Path::new(c).exists() {
            return Some(c.to_string());
        }
    }
    if let Ok(local) = jcode_env::var("LOCALAPPDATA") {
        let p = format!(r"{}\Microsoft\WinGet\Links\alacritty.exe", local);
        if std::path::Path::new(&p).exists() {
            return Some(p);
        }
    }
    let output = jcode_env::command("where").arg("alacritty").output().ok()?;
    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = stdout.lines().next() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn startup_dir() -> PathBuf {
    let appdata = jcode_env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default\AppData\Roaming"));
    appdata.join(r"Microsoft\Windows\Start Menu\Programs\Startup")
}
fn startup_shortcut_path() -> PathBuf {
    startup_dir().join("jcode-hotkey.lnk")
}

fn hotkey_vbs_path() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?
        .join("hotkey")
        .join("jcode-hotkey-launcher.vbs"))
}

fn legacy_hotkey_ps1_path() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?
        .join("hotkey")
        .join("jcode-hotkey.ps1"))
}

fn remove_file_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("failed to remove {}", path.display())),
    }
}

fn ps_single_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "''"))
}

fn render_stop_windows_hotkey_listeners_script(current_pid: u32) -> String {
    format!(
        r#"
$current = {current_pid}
Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
  Where-Object {{
    ($_.ProcessId -ne $current) -and ($_.ProcessId -ne $PID) -and (
      (($_.Name -eq 'powershell.exe' -or $_.Name -eq 'pwsh.exe') -and $_.CommandLine -like '*jcode-hotkey*') -or
      (($_.Name -eq 'jcode.exe') -and $_.CommandLine -like '*--listen-windows-hotkey*')
    )
  }} |
  ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}
"#
    )
}

fn stop_windows_hotkey_listeners() {
    let script = render_stop_windows_hotkey_listeners_script(std::process::id());
    let _ = jcode_env::command("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output();
}

fn render_startup_shortcut_script(shortcut_path: &Path, exe_path: &Path) -> String {
    let listener_command = format!(
        "& {} setup-hotkey --listen-windows-hotkey",
        ps_single_quote(&exe_path.to_string_lossy())
    );
    let listener_arguments = format!(
        "-NoProfile -ExecutionPolicy RemoteSigned -WindowStyle Hidden -Command \"{listener_command}\""
    );
    format!(
        r#"
$ErrorActionPreference = "Stop"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut({shortcut_path})
$shortcut.TargetPath = 'powershell.exe'
$shortcut.Arguments = {listener_arguments}
$shortcut.Description = 'jcode global launch hotkey listener'
$shortcut.WindowStyle = 7
$shortcut.Save()
Write-Output 'OK'
"#,
        shortcut_path = ps_single_quote(&shortcut_path.to_string_lossy()),
        listener_arguments = ps_single_quote(&listener_arguments),
    )
}

fn create_startup_shortcut(exe_path: &Path) -> Result<()> {
    let startup_dir = startup_dir();
    std::fs::create_dir_all(&startup_dir)?;
    let shortcut_path = startup_shortcut_path();
    let script = render_startup_shortcut_script(&shortcut_path, exe_path);

    let output = jcode_env::command("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()?;
    if !output.status.success() {
        anyhow::bail!(
            "Failed to create startup shortcut: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains("OK") {
        anyhow::bail!("Startup shortcut creation did not confirm success");
    }
    Ok(())
}

pub(super) fn uninstall_windows_hotkey_listener() -> Result<()> {
    stop_windows_hotkey_listeners();
    remove_file_if_exists(&startup_shortcut_path())?;
    remove_file_if_exists(&hotkey_vbs_path()?)?;
    remove_file_if_exists(&legacy_hotkey_ps1_path()?)?;

    let mut state = SetupHintsState::load();
    state.hotkey_configured = false;
    state.hotkey_dismissed = true;
    state.save()?;
    eprintln!("  \x1b[32m✓\x1b[0m Removed jcode Windows launch-hotkey listener");
    Ok(())
}

fn create_hotkey_shortcut(_use_alacritty: bool) -> Result<()> {
    let config = effective_windows_launch_hotkeys_config();
    if config.enabled == Some(false) {
        uninstall_windows_hotkey_listener()?;
        anyhow::bail!("[launch_hotkeys].enabled is false; removed Windows hotkey listener");
    }

    let entries = resolve_windows_hotkeys();
    if !entries
        .iter()
        .any(|entry| windows_hotkeys::hotkey_to_win32(entry).is_some())
    {
        anyhow::bail!("no registerable launch hotkeys in config");
    }

    let exe = std::env::current_exe()?;
    let hotkey_dir = storage::jcode_dir()?.join("hotkey");
    std::fs::create_dir_all(&hotkey_dir)?;
    stop_windows_hotkey_listeners();

    // Upgrade cleanup: older builds generated a PowerShell listener. The new
    // first-party lifecycle runs the Rust binary directly and removes the stale
    // script so future upgrades cannot accidentally resurrect it.
    remove_file_if_exists(&legacy_hotkey_ps1_path()?)?;
    remove_file_if_exists(&hotkey_vbs_path()?)?;
    create_startup_shortcut(&exe)?;

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let start_output = jcode_env::command(&exe)
        .args(["setup-hotkey", "--listen-windows-hotkey"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(e) = start_output {
        eprintln!(
            "  \x1b[33m⚠\x1b[0m  Could not start hotkey listener now: {}",
            e
        );
        eprintln!("    It will start automatically on next login.");
    }

    Ok(())
}

/// Build the TUI startup notice for the Windows launch hotkeys (or `None` when
/// there is nothing to show). Mirrors the macOS/Linux notices with Windows-native
/// display labels. Only shown once the listener is configured, since Windows needs the
/// interactive `jcode setup-hotkey` flow to install it.
pub(super) fn windows_launch_hotkeys_notice(state: &SetupHintsState) -> Option<StartupHints> {
    if !state.hotkey_configured {
        return None;
    }
    let config = super::load_launch_hotkeys_config();
    if config.enabled == Some(false) {
        return None;
    }

    let rows: Vec<LaunchHotkeyRow> = resolve_windows_hotkeys()
        .into_iter()
        .filter(|hk| windows_hotkeys::hotkey_to_win32(hk).is_some())
        .map(|hk| LaunchHotkeyRow {
            chord: hk.chord.canonical(),
            display: windows_hotkeys::display_windows_hotkey(&hk),
            label: hk.label.clone(),
            self_dev: hk.self_dev,
        })
        .collect();

    let lines = launch_hotkey_notice_lines(&rows, &state.launch_hotkey_usage, state.launch_count)?;

    Some(StartupHints::with_status_and_display(
        "Launch hotkeys available".to_string(),
        "Launch hotkeys",
        compact_launch_hotkey_notice(&lines),
    ))
}

/// Reinstall the Windows hotkey listener after the `[launch_hotkeys]` config
/// changed. No-op unless the user already configured the hotkey (we never
/// install behind someone who opted out). Best-effort.
pub(super) fn reinstall_windows_launch_hotkeys() {
    let state = SetupHintsState::load();
    if !state.hotkey_configured {
        return;
    }
    match refresh_windows_launch_hotkeys() {
        Ok(()) => jcode_logging::info("Reinstalled Windows launch hotkeys after config change"),
        Err(err) => jcode_logging::warn(&format!(
            "failed to reinstall Windows launch hotkeys: {err}"
        )),
    }
}

pub(super) fn refresh_windows_launch_hotkeys() -> Result<()> {
    let use_alacritty = detect_terminal() == "alacritty" || is_alacritty_installed();
    create_hotkey_shortcut(use_alacritty)
}

fn install_alacritty() -> Result<()> {
    eprintln!("  Installing Alacritty via winget...");
    eprintln!("  (Windows may ask for permission to install)\n");

    let status = jcode_env::command("winget")
        .args([
            "install",
            "-e",
            "--id",
            "Alacritty.Alacritty",
            "--accept-source-agreements",
        ])
        .status()?;

    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("winget install failed (exit code: {:?})", status.code())
    }
}

pub(super) fn run_setup_hotkey_windows() -> Result<()> {
    let mut state = SetupHintsState::load();
    let terminal = detect_terminal();
    let already_using_alacritty = terminal == "alacritty";

    eprintln!("\x1b[1mjcode setup-hotkey\x1b[0m");
    eprintln!();

    eprintln!(
        "  Detected terminal: {}",
        match terminal {
            "windows-terminal" => "Windows Terminal",
            "wezterm" => "WezTerm",
            "alacritty" => "Alacritty",
            _ => "Unknown",
        }
    );

    if is_alacritty_installed() && !already_using_alacritty {
        eprintln!("  Alacritty: \x1b[32minstalled\x1b[0m");
    } else if already_using_alacritty {
        eprintln!("  Alacritty: \x1b[32mactive\x1b[0m");
    } else {
        eprintln!("  Alacritty: \x1b[90mnot installed\x1b[0m");
    }
    eprintln!();

    if !already_using_alacritty && !is_alacritty_installed() {
        eprintln!("  Alacritty is optional. Choose n to use the hotkeys without installing it.");
        eprint!("  Install Alacritty? \x1b[32m[y]\x1b[0m/\x1b[90m[n]\x1b[0m: ");
        let _ = io::stderr().flush();
        let choice = read_choice();
        if choice == "y" || choice == "yes" {
            if !is_winget_available() {
                eprintln!("\n  \x1b[33m⚠\x1b[0m  winget not found. Install Alacritty manually:");
                eprintln!("     https://alacritty.org/\n");
            } else {
                match install_alacritty() {
                    Ok(()) => {
                        state.alacritty_configured = true;
                        eprintln!("  \x1b[32m✓\x1b[0m Alacritty installed!\n");
                    }
                    Err(e) => {
                        eprintln!("  \x1b[31m✗\x1b[0m Install failed: {}\n", e);
                    }
                }
            }
        }
        eprintln!();
    }

    let use_alacritty = already_using_alacritty || is_alacritty_installed();
    let terminal_name = if use_alacritty {
        "Alacritty"
    } else {
        "Windows Terminal"
    };

    eprintln!(
        "  Setting up global launch hotkeys → {} + jcode...",
        terminal_name
    );

    match create_hotkey_shortcut(use_alacritty) {
        Ok(()) => {
            state.hotkey_configured = true;
            state.launch_hotkey_tracking_version = super::LAUNCH_HOTKEY_TRACKING_VERSION;
            let _ = state.save();
            eprintln!("  \x1b[32m✓\x1b[0m Created launch hotkeys");
            eprintln!();
            eprintln!("  Press these anywhere, system-wide:");
            for hk in resolve_windows_hotkeys() {
                if windows_hotkeys::hotkey_to_win32(&hk).is_some() {
                    let suffix = if hk.self_dev { " [self-dev]" } else { "" };
                    eprintln!(
                        "    \x1b[1m{}\x1b[0m → {}{}",
                        windows_hotkeys::display_windows_hotkey(&hk),
                        hk.label,
                        suffix
                    );
                }
            }
            eprintln!();
            super::cli_launch_hints::install_cli_launch_hints_notice();
        }
        Err(e) => {
            eprintln!("  \x1b[31m✗\x1b[0m Failed: {}", e);
        }
    }

    Ok(())
}

pub(super) fn create_windows_desktop_shortcut(state: &mut SetupHintsState) -> Result<()> {
    let exe = std::env::current_exe()?;
    let exe_path = exe.to_string_lossy();

    let (target, args) = if is_alacritty_installed() {
        let alacritty = find_alacritty_path().unwrap_or_else(|| "alacritty".to_string());
        (alacritty, format!("-e \"{}\"", exe_path))
    } else {
        (exe_path.to_string(), String::new())
    };

    let desktop_dir = jcode_env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\Default".into());
    let shortcut_path = format!("{}\\Desktop\\jcode.lnk", desktop_dir);

    let ps_script = format!(
        r#"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut("{shortcut_path}")
$shortcut.TargetPath = "{target}"
$shortcut.Arguments = '{args}'
$shortcut.Description = "jcode - AI coding agent"
$shortcut.Save()
Write-Output "OK"
"#,
        shortcut_path = shortcut_path,
        target = target,
        args = args,
    );

    let output = jcode_env::command("powershell")
        .args(["-NoProfile", "-Command", &ps_script])
        .output()?;

    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.contains("OK") {
            state.desktop_shortcut_created = true;
            let _ = state.save();
            jcode_logging::info(&format!("Created desktop shortcut: {}", shortcut_path));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests;
