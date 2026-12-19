// Purpose: Own the listener mutex, register hotkeys and dispatch terminal launches with optional server prewarming.
// Invariants: Keep registration handles alive and let the keepalive pipe close when the listener exits.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-setup-hints/src/windows_hotkeys.rs
// ├── crates/jcode-sys/src/windows_part_01.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── external: Win32 [runtime]
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// └── crates/jcode-setup-hints/src/lib.rs
use super::windows_bindings::resolve_windows_hotkeys;
use crate::windows_hotkeys::{self, WindowsHotkey};
use anyhow::{Context, Result};
fn launch_windows_hotkey(entry: &WindowsHotkey) -> Result<()> {
    let exe = std::env::current_exe()?;
    let last_dir = super::mac_hotkey_last_dir_file()?
        .to_string_lossy()
        .into_owned();
    let last_repo = super::mac_hotkey_last_repo_file()?
        .to_string_lossy()
        .into_owned();
    let cwd = crate::launch_hotkeys::resolve_target_dir(&entry.dir, &last_dir, &last_repo);
    let mut args = Vec::new();
    if entry.self_dev {
        args.push("self-dev".to_string());
    }
    let command = jcode_terminal_launch::TerminalCommand::new(exe, args)
        .title("jcode")
        .fresh_spawn()
        .kind("launch-hotkey");

    let launched =
        jcode_terminal_launch::spawn_command_in_new_terminal_with(&command, &cwd, |cmd| {
            cmd.spawn().map(|_| ())
        })?;
    if !launched {
        anyhow::bail!("no terminal found to launch jcode");
    }
    Ok(())
}

fn prewarm_windows_server() -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe = std::env::current_exe()?;
    // The listener is launched at interactive login and remains resident, so
    // it is the natural place to pay the daemon's cold-start cost before the
    // user opens a terminal. The child keeps one lightweight server connection
    // open using stdin as a lifetime pipe. Killing or uninstalling this listener
    // closes the pipe, so the helper exits and normal server idle shutdown resumes.
    jcode_env::command(exe)
        .args(["--provider", "auto", "server", "keepalive"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

pub(super) fn run_windows_hotkey_listener() -> Result<()> {
    let entries: Vec<WindowsHotkey> = resolve_windows_hotkeys()
        .into_iter()
        .filter(|entry| windows_hotkeys::hotkey_to_win32(entry).is_some())
        .collect();
    if entries.is_empty() {
        return Ok(());
    }
    let _server_keepalive = prewarm_windows_server();
    windows_native_hotkey_loop(entries)
}

#[cfg(windows)]
fn windows_native_hotkey_loop(entries: Vec<WindowsHotkey>) -> Result<()> {
    use jcode_sys::windows::hotkey::{CopilotHook, Message, NamedMutex, Registration};

    const MUTEX_NAME: &str = "Local\\JcodeLaunchHotkeyListener";

    let mut retry_count = 0;
    let _mutex = loop {
        if let Some(mutex) =
            NamedMutex::create_unique(MUTEX_NAME).context("failed to create hotkey mutex")?
        {
            break mutex;
        }
        if retry_count >= 40 {
            jcode_logging::warn("previous Windows launch-hotkey listener is still exiting");
            return Ok(());
        }
        retry_count += 1;
        std::thread::sleep(std::time::Duration::from_millis(50));
    };

    let mut registered: Vec<(Registration, WindowsHotkey)> = Vec::new();
    let mut copilot_entry: Option<WindowsHotkey> = None;
    for (index, entry) in entries.into_iter().enumerate() {
        let Some((mods, vk)) = windows_hotkeys::hotkey_to_win32(&entry) else {
            continue;
        };
        let id = 0x4A00_i32 + index as i32;
        if windows_hotkeys::is_copilot_hotkey(&entry) {
            copilot_entry = Some(entry);
            continue;
        }
        match Registration::register(id, mods, vk) {
            Ok(registration) => registered.push((registration, entry)),
            Err(_) => jcode_logging::warn(&format!(
                "failed to register Windows launch hotkey {}",
                windows_hotkeys::display_windows_hotkey(&entry)
            )),
        }
    }

    let mut _copilot_hook = None;
    if copilot_entry.is_some() {
        match CopilotHook::install() {
            Ok(hook) => _copilot_hook = Some(hook),
            Err(error) => {
                jcode_logging::warn(&format!(
                    "failed to install Windows Copilot-key hook: {error}"
                ));
                copilot_entry = None;
            }
        }
    }

    if registered.is_empty() && copilot_entry.is_none() {
        anyhow::bail!("no Windows launch hotkeys could be registered");
    }

    while let Some(message) =
        jcode_sys::windows::hotkey::next_message().context("GetMessageW failed")?
    {
        let entry = match message {
            Message::Hotkey(id) => registered
                .iter()
                .find(|(registration, _)| registration.id() == id)
                .map(|(_, entry)| entry),
            Message::Copilot => copilot_entry.as_ref(),
            Message::Other => None,
        };
        if let Some(entry) = entry.cloned() {
            std::thread::spawn(move || {
                if let Err(err) = launch_windows_hotkey(&entry) {
                    jcode_logging::warn(&format!(
                        "failed to launch jcode from Windows hotkey: {err}"
                    ));
                }
            });
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn windows_native_hotkey_loop(_entries: Vec<WindowsHotkey>) -> Result<()> {
    Ok(())
}
