// Purpose: Construct remote model change events with optional error and effort fields.
// Invariants: The fixture keeps model and provider fixed and leaves route, context and credential overrides unset.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/model_changed_fixture.rs
// └── crates/jcode-base/src/protocol.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/model_changed_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
pub(super) fn model_changed_event(
    error: Option<&str>,
    reasoning_effort: Option<&str>,
) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::ModelChanged {
route_selection: None,
        context_window: None,
        id: 0,
        model: "gpt-5.6-terra".to_string(),
        provider_name: Some("OpenAI".to_string()),
        error: error.map(str::to_string),
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        resolved_credential: None,
        reasoning_effort: reasoning_effort.map(str::to_string),
    }
}
