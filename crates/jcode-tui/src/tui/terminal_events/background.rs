// Purpose: Select the plain or tmux-passthrough form of the background color query.
// Invariants: Probe passthrough once with a deadline and use a plain OSC query when support is unknown.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/terminal_events/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: tmux [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/terminal_events/background.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// └── crates/jcode-tui/src/tui/terminal_events/tests.rs
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub(super) fn background_query(passthrough: bool) -> &'static [u8] {
    if passthrough {
        // tmux caches ordinary OSC 11 replies at attachment. Ask the outer
        // terminal directly, doubling ESC bytes inside its DCS envelope.
        b"\x1bPtmux;\x1b\x1b]11;?\x1b\x1b\\\x1b\\"
    } else {
        b"\x1b]11;?\x1b\\"
    }
}

pub(super) fn tmux_passthrough_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let term = jcode_env::var_os("TERM")
            .map_or_else(String::new, |value| value.to_string_lossy().into_owned());
        if jcode_env::var_os("TMUX").is_none()
            || !(term.starts_with("tmux") || term.starts_with("screen"))
        {
            return false;
        }
        use std::process::Stdio;
        let Ok(mut child) = jcode_env::command("tmux")
            .args(["show-options", "-Apv", "allow-passthrough"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        // Only once per TUI, bounded so a broken/missing mux cannot stall input.
        let deadline = Instant::now() + Duration::from_millis(150);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    return child
                        .wait_with_output()
                        .is_ok_and(|output| matches!(output.stdout.trim_ascii(), b"on" | b"all"));
                }
                Ok(Some(_)) => return false,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                _ => {
                    if let Err(error) = child.kill() {
                        crate::logging::debug(&format!("Failed to stop tmux probe: {error}"));
                    }
                    if let Err(error) = child.wait() {
                        crate::logging::debug(&format!("Failed to reap tmux probe: {error}"));
                    }
                    return false;
                }
            }
        }
    })
}
