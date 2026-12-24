// Purpose: Drop daemon events of other or finished turns and pass admitted events to translation.
// Invariants: Turn identity is checked before activity changes. A scoped turn keeps its state when a control reply ends.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/context_cap.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/rewind_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests/citations.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/tool_controls.rs
// └── crates/jcode-harness-api-server/src/translate_tests_additional_tests.rs

use super::*;

mod admitted_event;

impl BridgeState {
    /// Translate one legacy server event (raw JSON) into API frames.
    pub fn legacy_event_to_api(&mut self, event: &Value) -> Vec<ServerFrame> {
        match event["type"].as_str().unwrap_or("") {
            "turn_state" => {
                let same_turn = self.turn_fence.accepts(event);
                if self.turn_fence.state(event) {
                    if !same_turn {
                        self.turn_usage = Default::default();
                    }
                    self.observed_turn_active = self.turn_fence.active();
                    self.activity_version += 1;
                }
                vec![]
            }
            "turn_started" => {
                let same_turn = self.turn_fence.accepts(&event["identity"]);
                if self.turn_fence.start(&event["identity"]) {
                    if !same_turn {
                        self.turn_usage = Default::default();
                    }
                    self.observed_turn_active = true;
                    self.activity_version += 1;
                }
                vec![]
            }
            "turn_event" => {
                if !self.turn_fence.accepts(&event["identity"]) {
                    return vec![];
                }
                let payload = &event["event"];
                if matches!(
                    payload["type"].as_str(),
                    Some("turn_event" | "turn_started" | "turn_state")
                ) {
                    return vec![];
                }
                let frames = self.legacy_event_to_api_inner(payload);
                if matches!(payload["type"].as_str(), Some("done" | "error")) {
                    self.turn_fence.complete();
                }
                frames
            }
            "done" | "error" if self.turn_fence.scoped() => {
                // Control response handlers still need their legacy terminal.
                let id = event["id"].as_u64().unwrap_or(0);
                if self.pending_message_id == Some(id) {
                    if !self.turn_fence.active() {
                        return self.legacy_event_to_api_inner(event);
                    }
                    if event["type"] == "error" {
                        self.pending_message_id = None;
                        return vec![ServerFrame::event(ApiEvent::Error {
                            code: ErrorCode::Internal,
                            message: event["message"].as_str().unwrap_or("").to_string(),
                        })];
                    }
                }
                if event["type"] == "error"
                    && let Some(index) = self
                        .pending_simple
                        .iter()
                        .position(|(pending_id, _, _)| *pending_id == id)
                {
                    let (_, api_id, _) = self.pending_simple.remove(index);
                    self.pending_control_done_ids.remove(&id);
                    self.pending_activity_snapshots.remove(&id);
                    return vec![ServerFrame::reply(
                        api_id,
                        ApiEvent::Error {
                            code: ErrorCode::Internal,
                            message: event["message"].as_str().unwrap_or("").to_string(),
                        },
                    )];
                }
                if self.pending_control_done_ids.contains(&id)
                    || self.pending_simple.iter().any(|(pending_id, _, kind)| {
                        *pending_id == id && *kind == SimpleKind::OkOnDone
                    })
                    || self.pending_attach_subscribe_id == Some(id)
                    || self
                        .pending_attach_id
                        .as_ref()
                        .is_some_and(|(state_id, _, _)| *state_id == id)
                {
                    let active = self.observed_turn_active;
                    let frames = self.legacy_event_to_api_inner(event);
                    self.observed_turn_active = active;
                    frames
                } else {
                    vec![]
                }
            }
            "interrupted"
            | "tokens"
            | "kv_cache_request"
            | "retry_rollback"
            | "text_delta"
            | "text_replace"
            | "text_suffix_replace"
            | "reasoning_delta"
            | "reasoning_done"
            | "tool_start"
            | "tool_input"
            | "tool_exec"
            | "tool_done"
            | "connection_phase"
            | "status_detail"
                if self.turn_fence.scoped() =>
            {
                vec![]
            }
            "state" if self.turn_fence.scoped() => {
                let mut snapshot = event.clone();
                snapshot["is_processing"] = Value::Bool(self.turn_fence.active());
                self.legacy_event_to_api_inner(&snapshot)
            }
            _ => self.legacy_event_to_api_inner(event),
        }
    }
}
