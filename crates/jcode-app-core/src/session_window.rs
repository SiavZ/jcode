// Purpose: Apply resume policy to other clients and plan Niri workspace and column moves.
// Invariants: Avoid moving ambiguous windows and focus adjacent or floating windows without changing their layout.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_window.rs
// ├── crates/jcode-app-core/src/session_window/tests.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: niri [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/session_window.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/session_window/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── src/cli/terminal/signals.rs
// └── src/cli/tui_launch/session_picker.rs
//! Acting on a session that another local client window already shows.
//!
//! Resume consults `display.resume_open_elsewhere` before attaching: `move`
//! brings the existing window to the user (niri IPC), `replace` closes the
//! other window's client so only the new one remains. Which client shows which
//! session comes from the `client_sessions` registry, so no server round trip
//! is needed. Linux only: the registry lookup and process walk read `/proc`.

use crate::client_focus::process_ancestry;
use crate::config::ResumeOpenElsewhere;

/// What happened to the other windows showing a session being resumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenElsewhereOutcome {
    /// Nothing to do: disabled, or no other window shows the session.
    Proceed,
    /// The existing window was brought here and focused. Do not attach again.
    Moved,
    /// This many other clients were asked to close. Attach as usual.
    Replaced(usize),
}

/// Apply `display.resume_open_elsewhere` for `session_id`.
pub fn apply_resume_open_elsewhere(session_id: &str) -> OpenElsewhereOutcome {
    let mode = crate::config::config().display.resume_open_elsewhere;
    if mode == ResumeOpenElsewhere::Off {
        return OpenElsewhereOutcome::Proceed;
    }
    let clients = crate::client_focus::clients_showing_session(session_id);
    if clients.is_empty() {
        return OpenElsewhereOutcome::Proceed;
    }
    if mode == ResumeOpenElsewhere::Move && bring_client_window_here(&clients) {
        return OpenElsewhereOutcome::Moved;
    }
    OpenElsewhereOutcome::Replaced(close_clients(&clients))
}

/// Signal a client uses to exit cleanly because another window took over its
/// session. Unlike SIGHUP/SIGTERM it never marks the session crashed.
#[cfg(unix)]
pub const CLIENT_REPLACED_SIGNAL: i32 = libc::SIGUSR1;

#[cfg(unix)]
fn close_clients(pids: &[u32]) -> usize {
    pids.iter()
        .filter(|pid| {
            let Ok(pid) = i32::try_from(**pid) else {
                return false;
            };
            // SAFETY: kill only sends a signal; the pid was just verified to be
            // a live jcode client by the registry lookup.
            pid > 1 && jcode_sys::kill(pid, CLIENT_REPLACED_SIGNAL).is_ok()
        })
        .count()
}

#[cfg(not(unix))]
fn close_clients(_pids: &[u32]) -> usize {
    0
}

fn niri_json(args: &[&str]) -> Option<serde_json::Value> {
    let output = jcode_env::command("niri")
        .arg("msg")
        .arg("-j")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            crate::logging::debug(&format!("niri query {args:?} unavailable: {error}"));
            return None;
        }
    };
    if !output.status.success() {
        return None;
    }
    match serde_json::from_slice(&output.stdout) {
        Ok(value) => Some(value),
        Err(error) => {
            crate::logging::warn(&format!("invalid niri query {args:?} response: {error}"));
            None
        }
    }
}

fn niri_action(args: &[String]) -> bool {
    jcode_env::command("niri")
        .args(["msg", "action"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A move the compositor should perform, derived from its JSON state.
#[derive(Debug, PartialEq, Eq)]
struct NiriMove {
    window_id: u64,
    /// Set when the window sits on another monitor.
    output: Option<String>,
    /// Set when the window is not already on the focused workspace.
    workspace_idx: Option<u64>,
    /// Set when the window is on the focused workspace but in another column:
    /// how to bring its column next to the one the user is looking at.
    column: Option<NiriColumnMove>,
}

/// Bring a window's column to just right of the focused column. Focusing a
/// far away column instead would scroll the user over to it.
#[derive(Debug, PartialEq, Eq)]
struct NiriColumnMove {
    /// The window shares its column, so it must be expelled into its own
    /// column first or its neighbours would be dragged along.
    expel: bool,
    /// 1-based index for `move-column-to-index`, applied after the expel.
    /// `None` when the expel alone already puts it in place.
    index: Option<u64>,
}

/// 1-based column of a tiled window. `None` for floating windows.
fn scrolling_column(window: &serde_json::Value) -> Option<u64> {
    window
        .get("layout")?
        .get("pos_in_scrolling_layout")?
        .get(0)?
        .as_u64()
}

/// Work out how to get `window` beside the focused column of the workspace
/// they share. `None` when it is already adjacent on the right, in the same
/// column alone, floating, or nothing tiled is focused.
fn plan_column_move(
    windows: &[serde_json::Value],
    window: &serde_json::Value,
    workspace_id: u64,
) -> Option<NiriColumnMove> {
    let workspace_of = |w: &serde_json::Value| w.get("workspace_id").and_then(|id| id.as_u64());
    let target = scrolling_column(window)?;
    let focused = windows
        .iter()
        .find(|w| {
            w.get("is_focused").and_then(|f| f.as_bool()) == Some(true)
                && workspace_of(w) == Some(workspace_id)
        })
        .and_then(scrolling_column)?;
    let window_id = window.get("id").and_then(|id| id.as_u64());
    let expel = windows.iter().any(|w| {
        w.get("id").and_then(|id| id.as_u64()) != window_id
            && workspace_of(w) == Some(workspace_id)
            && scrolling_column(w) == Some(target)
    });
    // Expelling puts the window in a new column right after its old one.
    let (current, focused) = if expel {
        (target + 1, focused + u64::from(target < focused))
    } else {
        (target, focused)
    };
    if current == focused {
        // Alone in the focused column: it is the focused window already.
        return None;
    }
    // Taking a column out from the left shifts the focused one down by one.
    let index = if current < focused {
        focused
    } else {
        focused + 1
    };
    let index = (index != current).then_some(index);
    (expel || index.is_some()).then_some(NiriColumnMove { expel, index })
}

/// Pick the single window owned by one of `ancestries` and work out how to get
/// it next to what the user is looking at. `None` when no window, or more than
/// one, matches: a terminal that hosts several windows in one process is
/// ambiguous, and moving the wrong one is worse than not moving any.
fn plan_niri_move(
    windows: &serde_json::Value,
    workspaces: &serde_json::Value,
    ancestries: &[Vec<u32>],
) -> Option<NiriMove> {
    let windows = windows.as_array()?;
    let workspaces = workspaces.as_array()?;
    let window_pid = |window: &serde_json::Value| window.get("pid").and_then(|pid| pid.as_u64());
    // Nearest ancestor that owns a window, for the first client that has one.
    let owner = ancestries.iter().find_map(|chain| {
        chain.iter().copied().find(|pid| {
            windows
                .iter()
                .any(|window| window_pid(window) == Some(u64::from(*pid)))
        })
    })?;
    let mut owned = windows
        .iter()
        .filter(|window| window_pid(window) == Some(u64::from(owner)));
    let window = owned.next()?;
    if owned.next().is_some() {
        return None;
    }
    let window_id = window.get("id")?.as_u64()?;
    let window_workspace = window.get("workspace_id").and_then(|id| id.as_u64());

    let focused = workspaces
        .iter()
        .find(|ws| ws.get("is_focused").and_then(|f| f.as_bool()) == Some(true))?;
    let focused_id = focused.get("id")?.as_u64()?;
    if window_workspace == Some(focused_id) {
        return Some(NiriMove {
            window_id,
            output: None,
            workspace_idx: None,
            column: plan_column_move(windows, window, focused_id),
        });
    }
    let output_of = |ws: &serde_json::Value| {
        ws.get("output")
            .and_then(|output| output.as_str())
            .map(str::to_string)
    };
    let focused_output = output_of(focused);
    let window_output = workspaces
        .iter()
        .find(|ws| ws.get("id").and_then(|id| id.as_u64()) == window_workspace)
        .and_then(output_of);
    Some(NiriMove {
        window_id,
        output: focused_output.filter(|output| Some(output) != window_output.as_ref()),
        workspace_idx: Some(focused.get("idx")?.as_u64()?),
        column: None,
    })
}

/// Bring the window hosting one of `client_pids` next to the focused column of
/// the focused workspace and focus it. Returns false when there is no niri, or
/// no unambiguous window.
fn bring_client_window_here(client_pids: &[u32]) -> bool {
    if cfg!(test) || jcode_env::var_os("NIRI_SOCKET").is_none() {
        return false;
    }
    let (Some(windows), Some(workspaces)) = (niri_json(&["windows"]), niri_json(&["workspaces"]))
    else {
        return false;
    };
    let ancestries: Vec<Vec<u32>> = client_pids
        .iter()
        .map(|pid| process_ancestry(*pid))
        .collect();
    let Some(plan) = plan_niri_move(&windows, &workspaces, &ancestries) else {
        return false;
    };
    let id = plan.window_id.to_string();
    if let Some(output) = plan.output {
        niri_action(&[
            "move-window-to-monitor".into(),
            "--id".into(),
            id.clone(),
            output,
        ]);
    }
    if let Some(idx) = plan.workspace_idx
        && !niri_action(&[
            "move-window-to-workspace".into(),
            "--window-id".into(),
            id.clone(),
            "--focus".into(),
            "false".into(),
            idx.to_string(),
        ])
    {
        return false;
    }
    if !niri_action(&["focus-window".into(), "--id".into(), id]) {
        return false;
    }
    // The column actions only act on the focused window, which is now ours.
    // Failing here leaves the window focused where it was, still a success.
    if let Some(column) = plan.column {
        if column.expel {
            // Not `expel-window-from-column`: that takes the bottom window of
            // the column, whichever one is focused.
            niri_action(&["consume-or-expel-window-right".into()]);
        }
        if let Some(index) = column.index {
            niri_action(&["move-column-to-index".into(), index.to_string()]);
        }
    }
    true
}
#[cfg(test)]
mod tests;
