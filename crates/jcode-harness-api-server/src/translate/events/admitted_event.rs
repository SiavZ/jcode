// Purpose: Translate one admitted daemon event into API frames and enrich attachment and fork frames.
// Invariants: Tool calls of another session are dropped before activity changes. Unknown event kinds yield no frames.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/background_progress.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity.rs
// ├── crates/jcode-harness-api-server/src/translate/usage.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

use crate::background_progress::parse_background_notification;

impl BridgeState {
    pub(super) fn legacy_event_to_api_inner(&mut self, event: &Value) -> Vec<ServerFrame> {
        let history_activity = if self.turn_fence.scoped() {
            Some(self.turn_fence.active())
        } else {
            event["activity"]["is_processing"].as_bool()
        };
        let kind = event["type"].as_str().unwrap_or("");
        if kind == "runtime_command_result" {
            let Some(api_id) = self.take_simple(
                event["id"].as_u64().unwrap_or(0),
                SimpleKind::RuntimeCommand,
            ) else {
                return vec![];
            };
            let Ok(command) = serde_json::from_value(event["command"].clone()) else {
                return vec![ServerFrame::reply(
                    api_id,
                    ApiEvent::Error {
                        code: ErrorCode::Internal,
                        message: "Invalid runtime command response".into(),
                    },
                )];
            };
            return vec![ServerFrame::reply(
                api_id,
                ApiEvent::RuntimeCommandResult {
                    session_id: self.session(),
                    command,
                    data: event["data"].clone(),
                    message: event["message"].as_str().unwrap_or("").into(),
                },
            )];
        }
        // Filter stale owner callbacks before updating any turn/text state.
        if kind == "tool_call"
            && (self.session_id.is_none()
                || event["session_id"].as_str() != self.session_id.as_deref())
        {
            return vec![];
        }
        if self.text_response_ended
            && matches!(
                kind,
                "text_delta" | "reasoning_delta" | "tool_start" | "tool_exec" | "tool_call"
            )
        {
            // A new response or execution commits the previous provider
            // attempt. Do not retract it if the next response retries before
            // producing any text (reasoning/tool output is replay-visible too).
            self.text_attempt.clear();
            self.text_response_ended = false;
        }
        if matches!(
            kind,
            "text_delta" | "reasoning_delta" | "tool_start" | "tool_exec" | "tool_call"
        ) || (kind == "connection_phase"
            && event["phase"].as_str().is_some_and(|phase| {
                matches!(
                    phase,
                    "authenticating"
                        | "connecting"
                        | "sending request"
                        | "waiting for response"
                        | "streaming"
                ) || phase.starts_with("retrying (")
            }))
        {
            self.observed_turn_active = true;
            self.activity_version += 1;
        }
        let mut frames = match kind {
            "tools" => self.tools_event(event),
            "tool_call" => self.tool_call_event(event),

            "session" => {
                let session_id = event["session_id"].as_str().unwrap_or("").to_string();
                // `session` is a broadcast lifecycle notification. The daemon
                // sends it for other live sessions too, so it cannot identify
                // which session this connection is attached to. Attachment
                // identity comes from the correlated `state` reply below.
                // Treating this broadcast as connection state made a panel for
                // session A start rejecting its own commands after session B
                // announced itself.
                vec![ServerFrame::event(ApiEvent::SessionStatus {
                    session_id,
                    status: "attached".into(),
                    pending_soft_interrupts: None,
                })]
            }
            "state" => self.state_event(event),
            "peer_user_message" => {
                // The daemon excludes the sender. Its peer event has no session
                // id, so never guess which attachment owns it during a switch.
                let (Some(session_id), Some(content)) =
                    (self.session_id.as_deref(), event["content"].as_str())
                else {
                    return vec![];
                };
                if self.pending_attach_id.is_some()
                    || session_id.is_empty()
                    || content.trim().is_empty()
                {
                    return vec![];
                }
                // Older daemons have no turn_started. Observe completion even
                // if the turn ends before any assistant output arrives.
                if !self.turn_fence.scoped() {
                    self.observed_turn_active = true;
                    self.activity_version += 1;
                }
                vec![ServerFrame::event(ApiEvent::PeerUserMessage {
                    session_id: session_id.into(),
                    content: content.into(),
                })]
            }
            "text_delta" => {
                let text = event["text"].as_str().unwrap_or("").to_string();
                let message_id = if text.is_empty() {
                    self.text_message_id.clone()
                } else {
                    let id = self.text_message_id();
                    if let Some((_, buffer, _)) = self.text_attempt.last_mut() {
                        buffer.push_str(&text);
                    }
                    Some(id)
                };
                vec![ServerFrame::event(ApiEvent::TextDelta {
                    session_id: self.session(),
                    text,
                    message_id,
                })]
            }
            "kv_cache_request" => {
                // Sent unconditionally immediately before complete_split, so
                // this is an actual provider-request boundary, not a status
                // heuristic. Late post-processing replacements precede it.
                self.turn_usage.next_attempt();
                let frames = self.finish_text();
                self.text_attempt.clear();
                self.text_response_ended = false;
                frames
            }
            "text_done" => self.finish_text(),
            "message_end" => {
                let frames = self.finish_text();
                // Post-processing can still replace wrapped-tool text after
                // MessageEnd. Retain it until the next response's first delta.
                self.text_response_ended = true;
                frames
            }
            "text_replace" => self.replace_text(event["text"].as_str().unwrap_or("")),
            "text_suffix_replace" => {
                match (event["old_text"].as_str(), event["new_text"].as_str()) {
                    (Some(old_text), Some(new_text)) => {
                        self.replace_text_suffix(old_text, new_text)
                    }
                    _ => vec![],
                }
            }
            "retry_rollback" => {
                self.turn_usage.next_attempt();
                let frames = self.replace_text("");
                self.text_message_id = None;
                self.text_attempt.clear();
                frames
            }
            "reasoning_delta" => vec![ServerFrame::event(ApiEvent::ReasoningDelta {
                session_id: self.session(),
                text: event["text"].as_str().unwrap_or("").to_string(),
            })],
            "reasoning_done" => vec![ServerFrame::event(ApiEvent::ReasoningDone {
                session_id: self.session(),
                duration_secs: event["duration_secs"].as_f64(),
            })],
            "mcp_ready" => self.mcp_ready_event(event),
            "connection_phase" => vec![ServerFrame::event(ApiEvent::ConnectionPhase {
                session_id: self.session(),
                phase: event["phase"].as_str().unwrap_or("connecting").to_string(),
            })],
            // Argument streaming is not an assistant-message boundary.
            "tool_start" => vec![ServerFrame::event(ApiEvent::ToolStart {
                session_id: self.session(),
                call_id: event["id"].as_str().unwrap_or("").to_string(),
                name: event["name"].as_str().unwrap_or("").to_string(),
            })],
            "tool_input" => vec![ServerFrame::event(ApiEvent::ToolInputDelta {
                session_id: self.session(),
                call_id: event["id"].as_str().unwrap_or("").to_string(),
                delta: event["delta"].as_str().unwrap_or("").to_string(),
            })],
            "tool_exec" => self.tool_exec_event(event),
            "tool_done" => self.tool_done_event(event),
            "side_panel_state" => {
                let session_id = event["session_id"].as_str().or(self.session_id.as_deref());
                match (session_id, event.get("snapshot")) {
                    (Some(session_id), Some(snapshot)) if !snapshot.is_null() => {
                        Self::side_panel_frame(session_id, snapshot)
                            .into_iter()
                            .collect()
                    }
                    _ => vec![],
                }
            }
            "applet_state" => {
                let session_id = event["session_id"].as_str().or(self.session_id.as_deref());
                match (session_id, event.get("snapshot")) {
                    (Some(session_id), Some(snapshot)) if !snapshot.is_null() => {
                        Self::applet_frame(session_id, snapshot)
                            .into_iter()
                            .collect()
                    }
                    _ => vec![],
                }
            }
            "side_pane_images" => vec![ServerFrame::event(ApiEvent::SidePaneImages {
                session_id: event["session_id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| self.session()),
                images: Self::images(event),
            })],
            "tokens" => {
                if self.observed_turn_active || self.pending_message_id.is_some() {
                    self.turn_usage = usage::TurnUsage::Current;
                }
                vec![ServerFrame::event(usage::tokens(self.session(), event))]
            }
            "kv_cache_miss" => vec![ServerFrame::event(usage::cache_miss(self.session(), event))],
            "done" => self.done_event(event),
            "turn_stopped" | "provider_guardrail" => self.turn_stopped_event(event, kind),
            "interrupted" => self.interrupted_event(),
            "wake_requested" => vec![ServerFrame::event(ApiEvent::WakeRequested {
                session_id: event["session_id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| self.session()),
                reason: event["reason"].as_str().unwrap_or("").to_string(),
                notification: event["notification"].as_str().unwrap_or("").to_string(),
            })],
            "context_message_added" => {
                let id = event["id"].as_u64().unwrap_or(0);
                if let Some(api_id) = self.take_simple(id, SimpleKind::ContextMessage) {
                    vec![ServerFrame::reply(api_id, ApiEvent::Ok)]
                } else {
                    vec![]
                }
            }
            "split_response" => self.split_response_event(event),
            "pong" => self
                .take_simple(event["id"].as_u64().unwrap_or(0), SimpleKind::Ping)
                .map_or_else(Vec::new, |api_id| {
                    vec![ServerFrame::reply(api_id, ApiEvent::Pong)]
                }),
            "conversation_replaced" => {
                event["session_id"]
                    .as_str()
                    .map_or_else(Vec::new, |session_id| {
                        vec![ServerFrame::event(ApiEvent::ConversationReplaced {
                            session_id: session_id.into(),
                        })]
                    })
            }
            "rewind_checkpoints" | "rewind_complete" => self.rewind_event(event),
            "history" => self.history_event(event, history_activity),
            // The model can change mid-session (`/model`, a cycle, or an auth
            // change re-resolving the route), so both pushes are forwarded.
            "context_cap_changed" => self.context_cap_changed_event(event),
            "model_changed" => self.model_changed_event(event),
            "reasoning_effort_changed" => self.reasoning_effort_changed_event(event),
            // Compaction is scheduled, not performed inline, and the daemon
            // reports refusal via `success: false` with a reason rather than
            // an error frame. Relayed as a real error so a client is not told
            // "done" about work that never happened.
            "compact_result" => self.compact_result_event(event),
            "session_renamed" => {
                let session_id = event["session_id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| self.session());
                vec![ServerFrame::event(ApiEvent::SessionRenamed {
                    session_id,
                    title: event["title"].as_str().map(str::to_string),
                    display_title: event["display_title"].as_str().unwrap_or("").to_string(),
                })]
            }
            "model_usage_updated" => self.model_usage_updated_event(event),
            "available_models_updated" => self.available_models_updated_event(event),
            // Background-task traffic reaches clients as a notification whose
            // body is the markdown the TUI renders. The API refuses to make
            // clients re-derive a progress bar from prose, so the two shapes
            // that matter (a progress tick and a task finishing) are parsed
            // into one typed event and everything else is dropped.
            "notification" => {
                let message = event["message"].as_str().unwrap_or("");
                match parse_background_notification(message) {
                    Some(mut progress) => {
                        progress.session_id = self.session();
                        vec![ServerFrame::event(progress.into_event())]
                    }
                    None => vec![],
                }
            }
            "ack" => self.ack_event(event),
            "error" => self.error_event(event),
            "soft_interrupt_injected" => self.soft_interrupt_injected_event(event),
            "soft_interrupt_queue" => {
                let pending = event["pending"].as_u64().unwrap_or(0) as u32;
                self.pending_soft_interrupts_at_done = (pending > 0).then_some(pending);
                vec![]
            }
            "soft_interrupts_cancelled" => self.soft_interrupts_cancelled_event(event),
            "background_tool_result" => self.background_tool_result_event(event),
            // Everything else on the legacy stream is not part of the stable
            // API surface yet; drop it.
            _ => vec![],
        };
        for frame in &mut frames {
            if let ApiEvent::Attached { session } | ApiEvent::SessionForked { session } =
                &mut frame.event
            {
                jcode_harness_api::enrich_sessions_from_local_edit_stats(std::slice::from_mut(
                    session,
                ));
                jcode_harness_api::enrich_sessions_from_local_swarm_state(std::slice::from_mut(
                    session,
                ));
            }
        }
        frames
    }
}
