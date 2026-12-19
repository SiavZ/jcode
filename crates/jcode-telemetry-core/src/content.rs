// Purpose: Prepare separately consented conversations and sanitized feedback for delivery.
// Invariants: Exclude empty messages and empty sanitized feedback and route transcripts through the dedicated queue.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── crates/jcode-telemetry-core/src/tests_additional_tests.rs
use super::*;

/// Queue one complete conversation transcript for the separately consented
/// content-sharing program. This path is intentionally distinct from anonymous
/// usage telemetry: it has its own endpoint, queue, backend storage, and an
/// explicit opt-in gate that is off by default.
pub fn record_transcript(
    provider: &str,
    model: &str,
    end_reason: SessionEndReason,
    messages: Value,
) -> bool {
    if !content_sharing_enabled() {
        return false;
    }
    let Some(id) = get_or_create_id() else {
        return false;
    };
    let message_count = messages.as_array().map_or(0, Vec::len);
    if message_count == 0 {
        return false;
    }
    let (schema_version, build_channel, is_git_checkout, is_ci, ran_from_cargo) =
        telemetry_envelope();
    let payload = serde_json::json!({
        "id": id,
        "event": "transcript",
        "upload_id": uuid::Uuid::new_v4().to_string(),
        "consent_version": 1,
        "schema_version": schema_version,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "build_channel": build_channel,
        "is_git_checkout": is_git_checkout,
        "is_ci": is_ci,
        "ran_from_cargo": ran_from_cargo,
        "provider": sanitize_telemetry_label(provider),
        "model": sanitize_telemetry_label(model),
        "end_reason": end_reason.as_str(),
        "message_count": message_count,
        "messages": messages,
    });
    send_transcript_payload(payload)
}

pub fn record_feedback(text: &str) {
    if !is_enabled() {
        return;
    }
    let Some(id) = get_or_create_id() else {
        return;
    };
    let feedback_text = sanitize_feedback_text(text);
    if feedback_text.is_empty() {
        logging::debug("skipping empty telemetry feedback after sanitization");
        return;
    }
    logging::info("recording telemetry feedback event");
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = FeedbackEvent {
        event_id: new_event_id(),
        id,
        session_id: current_session_id(),
        event: "feedback",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        feedback_rating: None,
        feedback_reason: None,
        feedback_text,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    send_background_event("feedback", serde_json::to_value(&event));
}
