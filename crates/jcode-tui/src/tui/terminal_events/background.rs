// Purpose: Define the timing of background color queries and select plain or tmux-passthrough encoding.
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

pub(super) const QUERY_INTERVAL: Duration = Duration::from_secs(5);
/// Query cadence once the terminal reported FocusLost. Regaining focus queries
/// immediately, so a background pane only needs an occasional refresh. Dozens
/// of parked clients each asking the terminal every five seconds also woke the
/// terminal emulator for every one of them.
pub(super) const UNFOCUSED_QUERY_INTERVAL: Duration = Duration::from_secs(60);
/// A client with no user input for this long is treated like a background
/// pane for query cadence. Focus reports alone are not enough: a terminal may
/// not send them, and a client that missed FocusLost believes it is focused
/// forever. Each query also costs a reply that wakes the input thread and the
/// event loop, which measured about one wakeup a second per parked client.
pub(super) const INPUT_IDLE_AFTER: Duration = Duration::from_secs(60);
/// How often to re-check whether runtime queries became enabled (config
/// change) when nothing else needs the timer.
pub(super) const DISABLED_RECHECK_INTERVAL: Duration = Duration::from_secs(60);
pub(super) const PREFIX_TIMEOUT: Duration = Duration::from_millis(250);
pub(super) const REPORT_TIMEOUT: Duration = Duration::from_secs(2);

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
