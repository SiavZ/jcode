// Purpose: Derive a status line from a runtime activity message.
// Invariants: Use the first nonempty line and a stable fallback for blank activity.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/activity_notice.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/activity_notice.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
pub(super) fn runtime_activity_status_notice(message: &str) -> String {
    message
        .lines()
        .find_map(|line| {
            let line = line.trim();
            (!line.is_empty()).then_some(line)
        })
        .unwrap_or("Jcode activity")
        .trim_matches('*')
        .trim()
        .trim_end_matches('.')
        .to_string()
}
