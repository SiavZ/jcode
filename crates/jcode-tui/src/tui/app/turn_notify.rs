// Purpose: Compose and route duration, progress and assistant summaries to terminal or desktop notifications.
// Invariants: Honor runtime, focus and duration settings and sanitize terminal control payloads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify/tests.rs
// ├── external: base64 [runtime]
// └── external: terminal notifications [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// └── crates/jcode-tui/src/tui/app/turn_notify/tests.rs
//! Desktop notification for completed long agent turns.
//!
//! When a turn finishes after a configurable duration (lower threshold when
//! the session has todos, since those indicate task-style work), the user gets
//! a compact desktop notification: session name + duration in the title, todo
//! progress and a short snippet of the final assistant text in the body. By
//! default it fires only while the terminal window is unfocused.

use super::App;
use crate::todo::TodoItem;
#[cfg(any(target_os = "macos", test))]
use base64::Engine as _;
#[cfg(target_os = "macos")]
use std::io::Write;

/// Maximum characters of assistant text shown in the notification body.
/// Notification banners truncate aggressively; keep the payload tight.
const SNIPPET_MAX_CHARS: usize = 120;

/// Per-todo title clip length for the notification body. Banners are narrow and
/// we may show two todos, so keep each tight.
const TODO_MAX_CHARS: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TurnNotification {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
}

impl App {
    /// Send a desktop notification for a just-completed turn when warranted.
    /// Call at turn completion, after the final assistant message is committed.
    pub(super) fn maybe_notify_turn_complete(&self, duration_secs: Option<f32>) {
        if !self.runtime_mode_allows_turn_notifications() {
            return;
        }
        let cfg = &crate::config::config().notifications;
        if !cfg.turn_complete {
            return;
        }
        if cfg.turn_complete_only_when_unfocused && self.client_focused() {
            return;
        }
        let Some(duration) = duration_secs else {
            return;
        };

        let todos = self
            .active_client_session_id()
            .map(load_session_todos)
            .unwrap_or_default();
        let threshold = if todos.is_empty() {
            cfg.turn_complete_min_secs
        } else {
            cfg.turn_complete_todo_min_secs
                .min(cfg.turn_complete_min_secs)
        };
        if (duration as u64) < threshold.max(1) {
            return;
        }

        let notification = build_turn_notification(
            self.active_client_session_id()
                .and_then(crate::id::extract_session_name),
            duration,
            &todos,
            self.last_assistant_text_for_notification().as_deref(),
        );
        let sound = cfg.turn_complete_sound.trim();
        let sound = (!sound.is_empty()).then_some(sound);
        if !send_originating_terminal_notification(
            &notification,
            self.active_client_session_id().unwrap_or("unknown"),
            sound,
        ) {
            crate::notifications::send_desktop_notification_rich(
                &notification.title,
                notification.subtitle.as_deref(),
                &notification.body,
                sound,
            );
        }
    }

    fn runtime_mode_allows_turn_notifications(&self) -> bool {
        matches!(self.runtime_mode(), super::AppRuntimeMode::RemoteClient) && !self.is_replay
    }

    /// Final assistant text of the turn, used for the notification snippet.
    fn last_assistant_text_for_notification(&self) -> Option<String> {
        self.display_messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
            .map(|m| m.content.clone())
    }
}

/// Ask the terminal to create the notification when it has a native protocol.
///
/// On macOS, a notification emitted by `osascript` belongs to the helper
/// process, so clicking it cannot identify, much less focus, the terminal pane
/// that owns this session. Kitty retains that origin natively. The bundled
/// broker records the controlling tty and uses it to return Terminal.app and
/// iTerm2 users to the exact originating tab/session when one is exposed.
#[cfg(target_os = "macos")]
fn send_originating_terminal_notification(
    notification: &TurnNotification,
    session_id: &str,
    sound: Option<&str>,
) -> bool {
    let term_program = jcode_env::var("TERM_PROGRAM").unwrap_or_default();
    let term = jcode_env::var("TERM").unwrap_or_default();
    let is_kitty = term_program.eq_ignore_ascii_case("kitty") || term == "xterm-kitty";

    // Kitty's OSC 99 path is strictly better than a generic helper because the
    // terminal itself can focus the exact originating surface. All other macOS
    // terminals use the LSUIElement broker when installed; it carries durable
    // route metadata and can target Terminal.app/iTerm2 by tty on click.
    if !is_kitty
        && crate::notifications::send_macos_turn_notification(
            &notification.title,
            notification.subtitle.as_deref(),
            &notification.body,
            sound,
        )
    {
        return true;
    }

    let sequence = if is_kitty {
        kitty_notification_sequence(notification, session_id)
    } else if term_program.eq_ignore_ascii_case("iTerm.app") {
        iterm_notification_sequence(notification)
    } else {
        return false;
    };

    // This runs on the TUI event thread, after the completed turn has rendered,
    // so one atomic write and flush cannot interleave with a frame draw.
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(sequence.as_bytes()).is_ok() && stdout.flush().is_ok()
}

#[cfg(not(target_os = "macos"))]
fn send_originating_terminal_notification(
    _notification: &TurnNotification,
    _session_id: &str,
    _sound: Option<&str>,
) -> bool {
    false
}

#[cfg(any(target_os = "macos", test))]
fn notification_text(notification: &TurnNotification) -> String {
    match notification.subtitle.as_deref() {
        Some(subtitle) => format!("{}\n{}", subtitle, notification.body),
        None => notification.body.clone(),
    }
}

#[cfg(any(target_os = "macos", test))]
fn osc_safe(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

#[cfg(any(target_os = "macos", test))]
fn kitty_notification_id(session_id: &str) -> String {
    let safe: String = session_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '+' | '.'))
        .take(128)
        .collect();
    format!(
        "jcode-turn-{}",
        if safe.is_empty() { "unknown" } else { &safe }
    )
}

#[cfg(any(target_os = "macos", test))]
fn kitty_notification_sequence(notification: &TurnNotification, session_id: &str) -> String {
    // OSC 99 is Kitty's desktop-notification protocol. Notifications are tied
    // to the originating Kitty window, which is what makes click-to-focus work.
    // Base64 is required because the body can contain a newline and OSC 99's
    // unencoded form forbids every C0/C1 control character.
    let encoder = base64::engine::general_purpose::STANDARD;
    let title = encoder.encode(notification.title.as_bytes());
    let body = encoder.encode(notification_text(notification).as_bytes());
    let id = kitty_notification_id(session_id);
    // Request focus explicitly instead of relying on Kitty's current default.
    // This is the protocol guarantee that clicking the completed notification
    // returns to the exact window that emitted it.
    format!(
        "\x1b]99;i={id}:d=0:e=1:p=title;{title}\x1b\\\x1b]99;i={id}:d=1:e=1:p=body:a=focus;{body}\x1b\\"
    )
}

#[cfg(any(target_os = "macos", test))]
fn iterm_notification_sequence(notification: &TurnNotification) -> String {
    // iTerm2's OSC 9 notification is likewise associated with its source tab.
    let text = osc_safe(&format!(
        "{}: {}",
        notification.title,
        notification_text(notification)
    ));
    format!("\x1b]9;{text}\x07")
}

fn load_session_todos(session_id: &str) -> Vec<TodoItem> {
    crate::todo::load_todos(session_id).unwrap_or_default()
}

/// Build the compact notification. Kept free of `App` for testability.
///
/// Layout (macOS):
///   title:    jcode · <session> · done in <dur>
///   subtitle: <todo progress, e.g. "3/5 todos · 1 blocked">
///   body:     names the work — "✓ <just done> · → <in progress>" or a
///             blocker ("⊘ <todo> needs <dep>"), falling back to the
///             assistant snippet when there are no todos.
pub(super) fn build_turn_notification(
    session_name: Option<&str>,
    duration_secs: f32,
    todos: &[TodoItem],
    last_assistant_text: Option<&str>,
) -> TurnNotification {
    let mut title = String::from("jcode");
    if let Some(name) = session_name {
        title.push_str(" · ");
        title.push_str(name);
    }
    title.push_str(" · done in ");
    title.push_str(&format_duration_compact(duration_secs));

    let subtitle = todo_progress_line(todos);

    // Prefer naming the actual work; fall back to the assistant snippet.
    let work_line = todo_work_line(todos);
    let snippet = last_assistant_text
        .map(summary_snippet)
        .filter(|s| !s.is_empty());

    let mut body = String::new();
    if let Some(work) = work_line {
        body.push_str(&work);
    } else if let Some(snippet) = snippet {
        body.push_str(&snippet);
    }
    if body.is_empty() {
        body.push_str("Turn finished");
    }

    TurnNotification {
        title,
        subtitle,
        body,
    }
}

/// "3/5 todos" plus "· 1 blocked" when relevant; None when no todos exist.
fn todo_progress_line(todos: &[TodoItem]) -> Option<String> {
    if todos.is_empty() {
        return None;
    }
    let total = todos.len();
    let completed = todos.iter().filter(|t| t.status == "completed").count();
    let blocked = todos
        .iter()
        .filter(|t| t.status != "completed" && !t.blocked_by.is_empty())
        .count();
    let mut line = if completed == total {
        format!("✓ all {} todos", total)
    } else {
        format!("{}/{} todos", completed, total)
    };
    if blocked > 0 {
        line.push_str(&format!(" · {} blocked", blocked));
    }
    Some(line)
}

/// Names the salient todo work for the body: a blocker if one is the reason the
/// turn stopped, otherwise the most recently completed item and what's next.
/// Returns None when there are no todos (caller falls back to the snippet).
fn todo_work_line(todos: &[TodoItem]) -> Option<String> {
    if todos.is_empty() {
        return None;
    }

    // A blocked, not-yet-done todo is the most actionable thing to surface.
    if let Some(blocked) = todos
        .iter()
        .find(|t| t.status != "completed" && !t.blocked_by.is_empty())
    {
        let dep = blocked
            .blocked_by
            .iter()
            .find_map(|id| resolve_todo_title(todos, id))
            .unwrap_or_else(|| blocked.blocked_by.join(", "));
        return Some(format!(
            "⊘ {} needs {}",
            clip_todo(&blocked.content),
            clip_todo(&dep)
        ));
    }

    let in_progress = todos
        .iter()
        .find(|t| t.status == "in_progress" || t.status == "in-progress");
    let last_done = todos.iter().rev().find(|t| t.status == "completed");

    let mut parts = Vec::new();
    if let Some(done) = last_done {
        let mut seg = format!("✓ {}", clip_todo(&done.content));
        if let Some(conf) = done.completion_confidence
            && conf == crate::todo::ConfidenceState::Speculative
        {
            seg.push_str(&format!(" (low conf: {})", conf.as_str()));
        }
        parts.push(seg);
    }
    if let Some(next) = in_progress {
        parts.push(format!("→ {}", clip_todo(&next.content)));
    } else if last_done.is_none() {
        // Nothing completed and nothing in progress: name the next pending item.
        if let Some(pending) = todos.iter().find(|t| t.status == "pending") {
            parts.push(format!("→ {}", clip_todo(&pending.content)));
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

fn resolve_todo_title(todos: &[TodoItem], id: &str) -> Option<String> {
    todos.iter().find(|t| t.id == id).map(|t| t.content.clone())
}

/// Clip a single todo title for inline display in the notification body.
fn clip_todo(s: &str) -> String {
    let cleaned = strip_markdown_inline(s.trim());
    truncate_chars(cleaned.trim(), TODO_MAX_CHARS)
}

/// First meaningful line of the assistant text, markdown-stripped and clipped.
fn summary_snippet(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty() && !l.starts_with("```") && !l.starts_with('|') && !l.starts_with("---")
        })
        .unwrap_or("");
    let cleaned = strip_markdown_inline(line);
    truncate_chars(cleaned.trim(), SNIPPET_MAX_CHARS)
}

fn strip_markdown_inline(line: &str) -> String {
    let line = line.trim_start_matches('#').trim_start();
    // List/quote markers.
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("> "))
        .unwrap_or(line);
    line.replace("**", "").replace('`', "")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn format_duration_compact(secs: f32) -> String {
    let secs = secs.max(0.0) as u64;
    if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        let m = secs / 60;
        let s = secs % 60;
        if s == 0 {
            format!("{}m", m)
        } else {
            format!("{}m {}s", m, s)
        }
    } else {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m == 0 {
            format!("{}h", h)
        } else {
            format!("{}h {}m", h, m)
        }
    }
}

#[cfg(test)]
mod tests;
