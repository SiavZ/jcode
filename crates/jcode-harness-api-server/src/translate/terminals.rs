// Purpose: Resolve acknowledgments, stop reasons, terminal errors and compaction results.
// Invariants: A control terminal cannot finish an unrelated turn. Text completion precedes turn completion.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/events.rs

use super::*;

impl BridgeState {
    /// A rejected control is not a failed model turn. Preserve streaming state
    /// and correlate only its request, retiring its completion bookkeeping.
    pub(super) fn control_error_reply(&mut self, id: u64, event: &Value) -> Option<ServerFrame> {
        let index = self
            .pending_simple
            .iter()
            .position(|(pending_id, _, kind)| {
                *pending_id == id
                    && matches!(
                        kind,
                        SimpleKind::ContextMessage
                            | SimpleKind::Tools
                            | SimpleKind::ToolControl
                            | SimpleKind::OkOnDone
                            | SimpleKind::OkOnHistory
                    )
            })?;
        let (_, api_id, _) = self.pending_simple.remove(index);
        self.pending_control_done_ids.remove(&id);
        self.pending_activity_snapshots.remove(&id);
        Some(ServerFrame::reply(
            api_id,
            ApiEvent::Error {
                code: ErrorCode::Internal,
                message: event["message"].as_str().unwrap_or("").to_string(),
            },
        ))
    }

    pub(super) fn done_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        if let Some(api_id) = self.take_simple(id, SimpleKind::OkOnDone) {
            self.pending_control_done_ids.remove(&id);
            return vec![ServerFrame::reply(api_id, ApiEvent::Ok)];
        }
        if let Some(api_id) = self.take_simple(id, SimpleKind::Detach) {
            self.pending_control_done_ids.remove(&id);
            self.session_id = None;
            self.turn_stop_reason = None;
            self.observed_turn_active = false;
            self.text_message_id = None;
            self.text_attempt.clear();
            return vec![ServerFrame::reply(api_id, ApiEvent::Ok)];
        }
        // Subscribe and controls also emit `done`. Exclude their ids,
        // but retain session-scoped completions fanned out by another
        // attachment or a server-initiated turn (whose id is zero).
        let completed_message = self.pending_message_id == Some(id);
        let completed_idle_interrupt = self.pending_soft_interrupt_ids.contains(&id);
        let control_done = self.pending_control_done_ids.remove(&id);
        let observed_done = self.observed_turn_active && !control_done && self.session_id.is_some();
        if completed_message || completed_idle_interrupt || observed_done {
            self.observed_turn_active = false;
            let stop_reason = self.turn_stop_reason.take();
            self.activity_version += 1;
            self.pending_message_id = None;
            // Any other retained soft interrupts were queued into the
            // turn which just ended. Their ids will not emit `done`.
            self.pending_soft_interrupt_ids.clear();
            let mut frames = self.finish_text();
            self.text_attempt.clear();
            frames.push(ServerFrame::event(ApiEvent::TurnDone {
                session_id: self.session(),
                success: Some(stop_reason.is_none()),
                stop_reason,
                pending_soft_interrupts: self.pending_soft_interrupts_at_done.take(),
            }));
            frames
        } else {
            vec![]
        }
    }

    pub(super) fn turn_stopped_event(&mut self, event: &Value, kind: &str) -> Vec<ServerFrame> {
        if self.session_id.is_none() || self.turn_stop_reason.is_some() {
            return vec![];
        }
        self.observed_turn_active = true;
        let reason = if kind == "provider_guardrail" {
            jcode_harness_api::TurnStopReason::ProviderGuardrail
        } else {
            serde_json::from_value(event["reason"].clone())
                .unwrap_or(jcode_harness_api::TurnStopReason::Unknown)
        };
        self.turn_stop_reason = Some(reason);
        vec![ServerFrame::event(ApiEvent::TurnStopped {
            session_id: self.session(),
            reason,
            message: event["message"]
                .as_str()
                .unwrap_or("The turn stopped unexpectedly.")
                .to_string(),
            provider_stop_reason: event["provider_stop_reason"]
                .as_str()
                .or_else(|| event["stop_reason"].as_str())
                .map(str::to_string),
        })]
    }

    pub(super) fn interrupted_event(&mut self) -> Vec<ServerFrame> {
        self.activity_version += 1;
        let mut frames = vec![];
        // Older runtimes may only emit Interrupted. An idle cancel is
        // not an abnormal turn, and a late notice after Done is not a
        // second stop. Keep observed activity until Done for observers.
        if self.turn_stop_reason.is_none()
            && (self.observed_turn_active || self.pending_message_id.is_some())
        {
            self.turn_stop_reason = Some(jcode_harness_api::TurnStopReason::Interrupted);
            frames.push(ServerFrame::event(ApiEvent::TurnStopped {
                session_id: self.session(),
                reason: jcode_harness_api::TurnStopReason::Interrupted,
                message: "The turn was interrupted by a cancellation request.".into(),
                provider_stop_reason: None,
            }));
        }
        frames.push(ServerFrame::event(ApiEvent::SessionStatus {
            session_id: self.session(),
            status: "cancelled".into(),
            pending_soft_interrupts: None,
        }));
        frames
    }

    pub(super) fn ack_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        // The daemon acking the in-flight `message` is the proof the
        // agent has the text: report it as its own event so a client
        // can move a message from "sent" to "acknowledged" without
        // waiting for the first token of the reply.
        if self.pending_message_id == Some(id) {
            // Acceptance starts a turn before any provider output. An
            // older idle snapshot must not stop this pre-stream turn.
            self.observed_turn_active = true;
            self.activity_version += 1;
            return vec![ServerFrame::event(ApiEvent::MessageAccepted {
                session_id: self.session(),
            })];
        }
        let Some(index) = self
            .pending_simple
            .iter()
            .position(|(legacy_id, _, _)| *legacy_id == id)
        else {
            return vec![];
        };
        let (_, api_id, kind) = self.pending_simple.remove(index);
        match kind {
            SimpleKind::Ok | SimpleKind::ToolControl => {
                vec![ServerFrame::reply(api_id, ApiEvent::Ok)]
            }
            SimpleKind::Credential {
                provider,
                configured,
            } => vec![ServerFrame::reply(
                api_id,
                ApiEvent::CredentialUpdated {
                    provider,
                    configured,
                },
            )],
            // Acks are not terminal replies for richer request kinds.
            other => {
                self.pending_simple.push((id, api_id, other));
                vec![]
            }
        }
    }

    pub(super) fn error_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        if let Some(reply) = self.control_error_reply(id, event) {
            return vec![reply];
        }
        self.activity_version += 1;
        self.observed_turn_active = false;
        let id = event["id"].as_u64().unwrap_or(0);
        self.pending_control_done_ids.remove(&id);
        self.pending_activity_snapshots.remove(&id);
        if let Some((state_id, api_id, target)) = self.pending_attach_id.as_ref()
            && (self.pending_attach_subscribe_id == Some(id) || *state_id == id)
        {
            let api_id = *api_id;
            let code = if target.is_some() {
                ErrorCode::UnknownSession
            } else {
                ErrorCode::Internal
            };
            self.pending_attach_id = None;
            self.pending_attach_subscribe_id = None;
            self.owns_attachment = false;
            self.pending_model_probe = None;
            self.pending_recovery_history = None;
            return vec![ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code,
                    message: event["message"].as_str().unwrap_or("").to_string(),
                },
            )];
        }
        self.pending_soft_interrupt_ids
            .retain(|pending_id| *pending_id != id);
        let message = event["message"].as_str().unwrap_or("").to_string();
        // A turn that fails ends with `error` *instead of* `done`, so
        // the turn is over: forget the pending message, or a later
        // unrelated `done` carrying the same id would be reported as
        // this turn finishing.
        let failed_message = self.pending_message_id == Some(id);
        if failed_message {
            self.pending_message_id = None;
        }
        let fork_api_id = self
            .pending_fork_id
            .filter(|(legacy_id, _)| *legacy_id == id)
            .map(|(_, api_id)| api_id);
        if fork_api_id.is_some() {
            self.pending_fork_id = None;
        }
        // Route to a pending request when possible, else stream it.
        let reply_to = fork_api_id.or_else(|| {
            self.pending_simple
                .iter()
                .position(|(legacy_id, _, _)| *legacy_id == id)
                .map(|index| self.pending_simple.remove(index).1)
        });
        let frame_event = ApiEvent::Error {
            code: ErrorCode::Internal,
            message,
        };
        let mut frames = vec![match reply_to {
            Some(api_id) => ServerFrame::reply(api_id, frame_event),
            None => ServerFrame::event(frame_event),
        }];
        if reply_to.is_none() && (self.turn_stop_reason.is_some() || failed_message) {
            let stop_reason = self
                .turn_stop_reason
                .take()
                .or(Some(jcode_harness_api::TurnStopReason::Failure));
            self.pending_message_id = None;
            self.pending_soft_interrupt_ids.clear();
            frames.extend(self.finish_text());
            self.text_attempt.clear();
            frames.push(ServerFrame::event(ApiEvent::TurnDone {
                session_id: self.session(),
                success: Some(stop_reason.is_none()),
                stop_reason,
                pending_soft_interrupts: self.pending_soft_interrupts_at_done.take(),
            }));
        }
        frames
    }

    pub(super) fn compact_result_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let Some(api_id) = self.take_simple(id, SimpleKind::Compact) else {
            return vec![];
        };
        let message = event["message"].as_str().unwrap_or("").to_string();
        if event["success"].as_bool() == Some(false) {
            return vec![ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::InvalidRequest,
                    message,
                },
            )];
        }
        vec![ServerFrame::reply(
            api_id,
            ApiEvent::Compacted {
                session_id: self.session(),
                message,
            },
        )]
    }
}
