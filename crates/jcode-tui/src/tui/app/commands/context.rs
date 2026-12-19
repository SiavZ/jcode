// Purpose: Provide the slash argument splitter and the active session id and working directory used by local commands.
// Invariants: Remote clients report the remote session id when one is known and fall back to the local session otherwise.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── external: std [runtime]
use super::App;

pub(in crate::tui::app) const REVIEW_PREFERRED_MODEL: &str = "gpt-5.5";
pub(super) fn slash_command_rest<'a>(trimmed: &'a str, command: &str) -> Option<&'a str> {
    if trimmed == command {
        Some("")
    } else {
        trimmed.strip_prefix(&format!("{} ", command))
    }
}
pub(in crate::tui::app) fn active_session_id(app: &App) -> String {
    if app.is_remote {
        app.remote_session_id
            .clone()
            .unwrap_or_else(|| app.session.id.clone())
    } else {
        app.session.id.clone()
    }
}
pub(in crate::tui::app) fn active_working_dir(app: &App) -> Option<std::path::PathBuf> {
    app.session
        .working_dir
        .as_deref()
        .map(std::path::PathBuf::from)
}
