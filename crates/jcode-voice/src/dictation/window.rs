// Purpose: Query focused window details through Niri IPC with a command fallback.
// Invariants: Bound socket waits and distinguish a successful no-focus reply from a failed lookup.
// Outbound module/file tree:
// crates/jcode-voice/src/dictation/window.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: Niri [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/dictation/window.rs
// ├── crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-voice/src/dictation/clients.rs
// └── crates/jcode-voice/src/dictation_tests.rs
use anyhow::{Context, Result};
use serde::Deserialize;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(super) struct NiriTimestamp {
    pub(super) secs: u64,
    pub(super) nanos: u32,
}

#[derive(Debug, Deserialize)]
pub(super) struct NiriFocusedWindow {
    #[serde(default)]
    pub(super) id: Option<u64>,
    pub(super) pid: u32,
    pub(super) title: Option<String>,
    #[serde(rename = "app_id")]
    pub(super) _app_id: Option<String>,
    #[serde(default)]
    pub(super) focus_timestamp: Option<NiriTimestamp>,
}

/// Ask niri over its IPC socket directly. Spawning `niri msg` costs a fork,
/// exec and dynamic link per call, which dominated the companion's idle CPU.
#[cfg(unix)]
fn focused_window_niri_socket() -> Option<Option<NiriFocusedWindow>> {
    let path = jcode_env::var_os("NIRI_SOCKET")?;
    match focused_window_niri_socket_at(&path) {
        Ok(window) => Some(window),
        Err(error) => {
            jcode_base::logging::debug(&format!(
                "Niri socket focus lookup failed, falling back to command: {error:#}"
            ));
            None
        }
    }
}

#[cfg(unix)]
pub(super) fn focused_window_niri_socket_at(
    path: &std::ffi::OsStr,
) -> Result<Option<NiriFocusedWindow>> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream =
        std::os::unix::net::UnixStream::connect(path).context("connect niri socket")?;
    let limit = Some(std::time::Duration::from_millis(500));
    stream
        .set_read_timeout(limit)
        .context("set niri read timeout")?;
    stream
        .set_write_timeout(limit)
        .context("set niri write timeout")?;
    stream
        .write_all(b"\"FocusedWindow\"\n")
        .context("request niri focused window")?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .context("read niri focused window")?;
    #[derive(Deserialize)]
    enum Reply {
        Ok(Inner),
    }
    #[derive(Deserialize)]
    enum Inner {
        FocusedWindow(Option<NiriFocusedWindow>),
    }
    match serde_json::from_str::<Reply>(&line).context("parse niri focused window")? {
        Reply::Ok(Inner::FocusedWindow(window)) => Ok(window),
    }
}

pub(super) fn focused_window_niri() -> Result<Option<NiriFocusedWindow>> {
    #[cfg(unix)]
    if let Some(window) = focused_window_niri_socket() {
        return Ok(window);
    }
    let output = jcode_env::command("niri")
        .args(["msg", "-j", "focused-window"])
        .output();

    let output = match output {
        Ok(output) => output,
        Err(_) => return Ok(None),
    };

    if !output.status.success() {
        return Ok(None);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(None);
    }

    let window: NiriFocusedWindow =
        serde_json::from_str(trimmed).context("failed to parse `niri msg -j focused-window`")?;
    Ok(Some(window))
}
