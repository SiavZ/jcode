// Purpose: Compare temporary overloads with permanent errors and check held-turn notices.
// Invariants: Exclude permanent statuses and reserve resend wording for retried user turns.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_classification.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// └── crates/jcode-tui/src/tui/app/remote.rs
use super::*;

#[test]
fn test_provider_overload_classifier() {
    use crate::tui::app::commands::is_provider_overload_error as overload;
    assert!(overload("status: 529 <unknown status code>"));
    assert!(overload("  status: 503 Service Unavailable\n"));
    assert!(overload(
        "stream error: We're experiencing heavy usage right now"
    ));
    assert!(!overload("status: 402 Payment Required"));
    assert!(!overload("status: 400 Bad Request"));
    assert!(!overload("status: 401 Unauthorized"));
    assert!(!overload("model_not_found"));
}

/// A user turn held after an overload is announced as "Resending your
/// message", while continuations and plain rate-limit resumes keep their
/// existing wording.
#[test]
fn test_held_user_turn_resend_notice_wording() {
    use crate::tui::app::remote::held_user_turn_resend_notice as notice;
    let mut pending = PendingRemoteMessage {
        jarvis_voice: false,
        content: "fix the flaky test".to_string(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: true,
        retry_attempts: 1,
        retry_at: None,
        overload_attempts: 0,
    };
    assert_eq!(
        notice(&pending).as_deref(),
        Some("✓ Resending your message (attempt 2)...")
    );
    pending.is_system = true;
    assert_eq!(
        notice(&pending),
        None,
        "system continuation keeps its wording"
    );
    pending.is_system = false;
    pending.retry_attempts = 0;
    assert_eq!(notice(&pending), None, "first send is not a resend");
    pending.retry_attempts = 1;
    pending.auto_retry = false;
    assert_eq!(
        notice(&pending),
        None,
        "rate-limit resume keeps its wording"
    );
}

/// A permanent 4xx (or model-not-found) whose body happens to contain an
/// overload phrase must not be classified as an overload: the provider
/// runtime refuses to retry these statuses, so the TUI must not resend them.
#[test]
fn test_provider_overload_classifier_excludes_permanent_errors() {
    use crate::tui::app::commands::is_provider_overload_error as overload;
    for status in [400, 401, 402, 403, 404, 405, 406, 422] {
        let error = format!(
            "chat request failed\n  status: {status} Error\n  response: model temporarily unavailable, try again in a moment"
        );
        assert!(!overload(&error), "status {status} must not be an overload");
    }
    assert!(!overload(
        "model_not_found: this model is temporarily unavailable"
    ));
    // Still an overload: 5xx, or the wording with no permanent status.
    assert!(overload(
        "status: 503 Service Unavailable\n  response: temporarily unavailable"
    ));
    assert!(overload(
        "stream error: server is busy, try again in a moment"
    ));
    // A provider mid-deploy, relayed inside the stream by a local proxy, is
    // held and resent by the TUI when the runtime's retries run out.
    assert!(overload(
        r#"HTTP 503: {"error":"We're deploying an update right now ⚙️ It only takes a few minutes and everything comes back on its own. Please try again shortly.","code":"DEPLOYING"}"#
    ));
    // The provider lost its own upstream mid-response. Resending works.
    assert!(overload(
        "OpenAI-compatible stream error\n  error: The model provider's stream was interrupted. Please retry."
    ));
}
