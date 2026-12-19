// Purpose: Register configured Carbon shortcuts and launch terminals for recognized presses.
// Invariants: Run the event loop on the main thread and resolve dynamic directories at dispatch time.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-sys/src/macos_frameworks.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── external: Carbon [runtime]
// ├── external: anyhow [runtime]
// └── external: global-hotkey [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// └── crates/jcode-setup-hints/src/lib.rs
#[cfg(target_os = "macos")]
use super::*;
#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::Result;
/// Run the macOS global-hotkey listener on the current (main) thread.
///
/// This must be called from `main()` before any tokio runtime is created, so
/// that the Core Foundation run loop driving Carbon hotkey events lives on the
/// real main thread. On non-macOS platforms this is a no-op that returns `Ok`.
pub fn run_macos_hotkey_listener_main_thread() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        run_macos_hotkey_listener()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos_run_loop {
    /// Promote this process to a UIElement application.
    ///
    /// A LaunchAgent started without an app bundle runs as a faceless background
    /// process with no window-server connection, so Carbon `RegisterEventHotKey`
    /// events are never delivered to it. Transforming the process type gives it
    /// the connection it needs while keeping it out of the Dock and menu bar.
    ///
    /// Returns the raw OSStatus (0 == `noErr`).
    pub fn promote_to_ui_element() -> i32 {
        jcode_sys::macos_frameworks::promote_to_ui_element()
    }

    /// Block forever on the Carbon application event loop, dispatching hotkey
    /// (and other Carbon) events as they arrive. Must run on the main thread
    /// that created the hotkey manager. Unlike a bare `CFRunLoopRun()` it
    /// services the Carbon event target `RegisterEventHotKey` dispatches through.
    pub fn run_forever() {
        jcode_sys::macos_frameworks::run_application_event_loop();
    }
}

#[cfg(target_os = "macos")]
pub(super) fn run_macos_hotkey_listener() -> Result<()> {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use jcode_terminal_launch::{TerminalCommand, spawn_command_in_new_terminal_with};

    // `global-hotkey` on macOS registers a Carbon hotkey (`RegisterEventHotKey`)
    // whose events are dispatched through the application's Carbon event target,
    // serviced by the **main thread's** event loop. Two things are required for a
    // LaunchAgent (started without an app bundle) to actually receive them:
    //
    //   1. The process must be promoted from a faceless background process to a
    //      UIElement application (`TransformProcessType`). Without a window-server
    //      connection, Carbon never delivers hotkey events at all. This was the
    //      reason Cmd+; stayed dead even after the run-loop fix.
    //   2. The main thread must run the Carbon application event loop
    //      (`RunApplicationEventLoop`), not a bare `CFRunLoopRun()`.
    //
    // This function is invoked directly from `main()` before the tokio runtime is
    // built, so it runs on the real main thread. We install an event handler that
    // launches jcode on key-down, then hand the thread to the event loop so the
    // handler is invoked whenever the hotkey fires. Using the event handler
    // (rather than polling the channel) avoids both busy-spinning and latency.

    // The listener runs as its own launchd process and never goes through the
    // normal startup path, so initialize logging here. Diagnostics land in the
    // standard jcode log plus the plist's StandardOut/ErrorPath.
    jcode_logging::init();
    macos_hotkey_log("starting macOS jcode launch hotkey listener");

    let status = macos_run_loop::promote_to_ui_element();
    if status != 0 {
        macos_hotkey_log(&format!(
            "warning: TransformProcessType returned status {status}; \
             hotkeys may not be delivered to this process"
        ));
    }

    let manager =
        GlobalHotKeyManager::new().context("failed to initialize global hotkey manager")?;

    // Register each configured launch hotkey and map its registration id directly
    // to a cwd + jcode argv. Older versions dispatched through generated shell
    // scripts; keeping this direct avoids a shell/AppleScript hop and prevents
    // stale script contents from disagreeing with the live config.
    let launches = load_direct_hotkey_launches();
    let mut launch_for_id: std::collections::HashMap<u32, DirectHotkeyLaunch> =
        std::collections::HashMap::new();
    for entry in &launches {
        let Some(chord) = keymap::KeyChord::parse(&entry.chord) else {
            macos_hotkey_log(&format!("skipping unparseable chord: {}", entry.chord));
            continue;
        };
        let Some(hotkey) = launch_hotkeys::chord_to_global_hotkey(&chord) else {
            macos_hotkey_log(&format!("skipping unregisterable chord: {}", entry.chord));
            continue;
        };
        match manager.register(hotkey) {
            Ok(()) => {
                launch_for_id.insert(hotkey.id(), entry.clone());
                macos_hotkey_log(&format!(
                    "registered {} → {} ({})",
                    chord.display(),
                    entry.dir,
                    entry.label
                ));
            }
            Err(err) => macos_hotkey_log(&format!(
                "failed to register {} hotkey: {err}",
                chord.display()
            )),
        }
    }

    if launch_for_id.is_empty() {
        anyhow::bail!("failed to register any jcode launch hotkey");
    }

    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "jcode".to_string());

    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state != HotKeyState::Pressed {
            return;
        }
        if let Some(launch) = launch_for_id.get(&event.id) {
            macos_hotkey_log(&format!(
                "hotkey pressed; launching {} in {}",
                launch.label,
                launch.resolved_cwd().display()
            ));
            let cwd = launch.resolved_cwd();
            let mut args = vec!["--spawn-hotkey".to_string(), launch.chord.clone()];
            args.extend(launch.args.clone());
            let command = TerminalCommand::new(&exe_path, args)
                .fresh_spawn()
                .kind("hotkey")
                .spawn_env("JCODE_SPAWN_LABEL", launch.label.clone());
            match spawn_command_in_new_terminal_with(&command, &cwd, |cmd| cmd.spawn().map(|_| ()))
            {
                Ok(true) => {}
                Ok(false) => {
                    macos_hotkey_log("failed to launch jcode: no terminal candidate worked")
                }
                Err(err) => macos_hotkey_log(&format!("failed to launch jcode: {err}")),
            }
        }
    }));

    macos_hotkey_log("macOS jcode launch hotkeys registered; entering event loop");
    // Keep the manager alive for the lifetime of the event loop so the hotkey
    // registration and event handler stay installed.
    let _manager = manager;
    // Hand the main thread to the Carbon event loop so hotkey events are
    // delivered. This normally never returns for our long-lived listener.
    macos_run_loop::run_forever();
    macos_hotkey_log("macOS jcode launch hotkey event loop exited");
    Ok(())
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone)]
struct DirectHotkeyLaunch {
    chord: String,
    dir: String,
    last_dir_file: String,
    last_repo_file: String,
    args: Vec<String>,
    label: String,
}

#[cfg(target_os = "macos")]
impl DirectHotkeyLaunch {
    fn resolved_cwd(&self) -> PathBuf {
        launch_hotkeys::resolve_target_dir(&self.dir, &self.last_dir_file, &self.last_repo_file)
    }
}

/// Load the live config into concrete direct-launch entries for the listener.
/// Dynamic targets (`$LAST_DIR`, `$LAST_REPO`) keep their source files and are
/// resolved at keypress time, so "last project" tracks new launches without a
/// listener restart.
#[cfg(target_os = "macos")]
fn load_direct_hotkey_launches() -> Vec<DirectHotkeyLaunch> {
    let (exe_path, last_dir, last_repo) = crate::launch_paths();
    let config = load_launch_hotkeys_config();

    launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo)
        .into_iter()
        .map(|entry| DirectHotkeyLaunch {
            chord: entry.chord,
            dir: entry.dir,
            last_dir_file: last_dir.clone(),
            last_repo_file: last_repo.clone(),
            args: entry.args,
            label: entry.label,
        })
        .collect()
}

/// Log a hotkey-listener diagnostic to both the jcode log and stderr.
///
/// The LaunchAgent redirects stdout/stderr to log files in the hotkey support
/// dir, so emitting to stderr here makes the listener's lifecycle observable
/// even before/without the structured logger.
#[cfg(target_os = "macos")]
fn macos_hotkey_log(message: &str) {
    jcode_logging::info(message);
    eprintln!("[jcode hotkey] {message}");
}
