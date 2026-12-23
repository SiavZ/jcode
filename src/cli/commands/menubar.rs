// Purpose: Count live sessions, format the menu bar text and run the menubar command.
// Invariants: Child and debug sessions are left out of the macOS menu.
// Outbound module/file tree:
// src/cli/commands/menubar.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── src/cli/commands/menubar/helper_process.rs
// ├── src/cli/commands/menubar/macos.rs
// ├── src/cli/commands/menubar/sandbox.rs
// └── src/cli/commands/menubar_tests.rs
//! `jcode menubar` - a lightweight live indicator of how many jcode sessions
//! are running and how many are actively streaming a model response.
//!
//! On macOS this renders a native menu bar (`NSStatusItem`) item that updates
//! roughly once a second by reading the on-disk active-pid / streaming
//! registries (see `crate::session::session_counts`). On other platforms (and
//! with `--once` / `--json`) it just prints the current counts.

use anyhow::Result;
use serde::Serialize;

use crate::session::{self, SessionCounts, SessionPresence};

mod helper_process;
#[cfg(target_os = "macos")]
mod macos;
mod sandbox;

pub use helper_process::ensure_menubar_helper_running;

// `tests` reaches these through `use super::*`.
#[cfg(all(test, target_os = "macos"))]
use helper_process::live_menubar_helper_pids;
#[cfg(test)]
use helper_process::{is_menubar_process_args, menubar_helper_pids};
#[cfg(all(test, unix))]
use sandbox::{is_menubar_sandbox, passwd_home_dir, passwd_home_dir_for_uid};

#[derive(Debug, Serialize)]
struct CountsReport {
    total: usize,
    streaming: usize,
}

impl From<SessionCounts> for CountsReport {
    fn from(counts: SessionCounts) -> Self {
        Self {
            total: counts.total,
            streaming: counts.streaming,
        }
    }
}

/// Return whether a persisted session represents a top-level session opened by
/// the user. The shared server also tracks internal debug/swarm runtimes in the
/// active-PID registry, but those are implementation details rather than menu
/// entries.
fn load_user_root_session(session_id: &str) -> Option<bool> {
    session::Session::load_startup_stub(session_id)
        .ok()
        .map(|session| session.parent_id.is_none() && !session.is_debug)
}

fn user_root_session_presence() -> Vec<SessionPresence> {
    session::user_session_presence()
        .into_iter()
        // A marker can briefly precede its first persisted snapshot. Keep an
        // unknown session visible for this read rather than hiding a new window.
        .filter(|presence| load_user_root_session(&presence.session_id).unwrap_or(true))
        .collect()
}

fn counts_for_presence(sessions: &[SessionPresence]) -> SessionCounts {
    SessionCounts {
        total: sessions.len(),
        streaming: sessions.iter().filter(|session| session.streaming).count(),
    }
}

/// Format the compact title shown next to the menu bar icon.
///
/// Always shows both the streaming and total counts directly in the menu bar
/// (e.g. "0/3" idle, "2/7" while streaming) so the live state is visible at a
/// glance without opening the dropdown. Keep a visible title even when the symbol is unavailable.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn format_menubar_title(counts: SessionCounts) -> String {
    format!("{}/{}", counts.streaming, counts.total)
}

/// Human-readable one-line summary used for `--once` and the menu header.
pub(crate) fn format_menubar_summary(counts: SessionCounts) -> String {
    format!(
        "{} streaming · {} session{} running",
        counts.streaming,
        counts.total,
        if counts.total == 1 { "" } else { "s" }
    )
}

/// Title for one session row in the dropdown menu. Match terminal window title
/// semantics: the emoji identifies the session, while a custom/todo-derived
/// display title explains the work. Do not repeat the generated animal name.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn format_session_menu_item_title(session_id: &str, streaming: bool) -> String {
    let display_title = crate::process_title::terminal_display_title_for_id(session_id);
    format_session_menu_item_title_with_display(session_id, display_title.as_deref(), streaming)
}

#[cfg(any(test, target_os = "macos"))]
fn format_session_menu_item_title_with_display(
    session_id: &str,
    display_title: Option<&str>,
    streaming: bool,
) -> String {
    let display = crate::id::extract_session_name(session_id).unwrap_or(session_id);
    let icon = crate::id::session_icon(display);
    let label = crate::process_title::terminal_window_title(icon, display_title, None, false);
    if streaming {
        format!("{label} · streaming")
    } else {
        label
    }
}

pub fn run_menubar_command(once: bool, json: bool) -> Result<()> {
    if json {
        let report = CountsReport::from(counts_for_presence(&user_root_session_presence()));
        println!("{}", serde_json::to_string(&report)?);
        return Ok(());
    }

    if once {
        println!(
            "{}",
            format_menubar_summary(counts_for_presence(&user_root_session_presence()))
        );
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        macos::run_status_item_app();
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        eprintln!(
            "The live menu bar indicator is only available on macOS. \
             Showing current counts instead (use --once or --json for scripting):"
        );
        println!("{}", format_menubar_summary(session::user_session_counts()));
        Ok(())
    }
}

#[cfg(test)]
#[path = "menubar_tests.rs"]
mod tests;
