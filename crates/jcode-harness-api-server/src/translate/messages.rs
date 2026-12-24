// Purpose: Forward prompts and soft interrupts and report injections, cancellations and background tool results.
// Invariants: Context-only messages retain separate completion IDs. Filtered cancellation requires daemon support.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// └── crates/jcode-harness-api-server/src/translate/requests.rs

use super::*;

impl BridgeState {
    pub(super) fn send_message_request(&mut self, api_id: u64, request: &Value) -> Vec<Outbound> {
        let id = self.legacy_id();
        let no_reply = request["no_reply"].as_bool().unwrap_or(false);
        if no_reply {
            self.pending_simple
                .push((id, api_id, SimpleKind::ContextMessage));
        } else {
            self.pending_message_id = Some(id);
        }
        let mut message = json!({
            "type": "message",
            "id": id,
            "content": request["content"].as_str().unwrap_or(""),
        });
        if no_reply {
            message["no_reply"] = json!(true);
        }
        if let Some(reminder) = request["system_reminder"].as_str() {
            message["system_reminder"] = json!(reminder);
        }
        if let Some(images) = request["images"].as_array()
            && !images.is_empty()
        {
            message["images"] = json!(images);
        }
        vec![Outbound::Legacy(message)]
    }

    pub(super) fn soft_interrupt_request(&mut self, api_id: u64, request: &Value) -> Vec<Outbound> {
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::Ok));
        self.pending_soft_interrupt_ids.push(id);
        let mut interrupt = json!({
            "type": "soft_interrupt",
            "id": id,
            "content": request["content"].as_str().unwrap_or(""),
            "urgent": request["urgent"].as_bool().unwrap_or(false),
        });
        if let Some(images) = request["images"].as_array()
            && !images.is_empty()
        {
            interrupt["images"] = json!(images);
        }
        if let Some(client_id) = request["client_id"].as_str() {
            // Older daemons ignore the field, which is harmless here.
            interrupt["client_id"] = json!(client_id);
        }
        vec![Outbound::Legacy(interrupt)]
    }

    pub(super) fn cancel_soft_interrupts_request(
        &mut self,
        api_id: u64,
        request: &Value,
    ) -> Vec<Outbound> {
        let client_ids = match request.get("client_ids") {
            None | Some(Value::Null) => None,
            Some(Value::Array(ids)) if ids.iter().all(Value::is_string) => Some(
                ids.iter()
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect::<Vec<_>>(),
            ),
            Some(_) => {
                return Self::error_reply(
                    api_id,
                    ErrorCode::InvalidRequest,
                    "`client_ids` must be an array of strings",
                );
            }
        };
        let id = self.legacy_id();
        match client_ids {
            Some(client_ids) => {
                // An older daemon ignores the filter and would clear
                // the whole queue: refuse instead of over-cancelling.
                if !self.soft_interrupt_ids_supported {
                    return Self::error_reply(
                        api_id,
                        ErrorCode::UnknownRequest,
                        "daemon does not advertise the soft_interrupt_ids capability",
                    );
                }
                self.pending_simple
                    .push((id, api_id, SimpleKind::SoftInterruptCancel));
                vec![Outbound::Legacy(json!({
                    "type": "cancel_soft_interrupts",
                    "id": id,
                    "client_ids": client_ids,
                }))]
            }
            None => {
                self.pending_simple.push((id, api_id, SimpleKind::Ok));
                vec![Outbound::Legacy(
                    json!({"type": "cancel_soft_interrupts", "id": id}),
                )]
            }
        }
    }

    pub(super) fn soft_interrupt_injected_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        // Daemon-originated injections (background task results,
        // system notes) are also turn boundaries an embedder may care
        // about, so forward every injection, not only id-bearing ones.
        let client_ids: Vec<String> = event["client_ids"].as_array().map_or_else(Vec::new, |ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect()
        });
        // Injection precedes the response that sees it: whatever text
        // was open belongs to the previous response.
        let mut frames = self.finish_text();
        self.observed_turn_active = true;
        self.activity_version += 1;
        let display_role = event["display_role"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                if !client_ids.is_empty() {
                    return None;
                }
                let role =
                    jcode_harness_api::transcript::history_role("user", event["content"].as_str()?);
                (role != "user").then(|| role.to_owned())
            });
        // A context injection is a boundary too, but its model-only
        // payload must never be rendered as a peer's prompt.
        let content = event["content"]
            .as_str()
            .filter(|text| {
                !text.trim().is_empty()
                    && self.pending_attach_id.is_none()
                    && self.session_id.as_deref().is_some_and(|id| !id.is_empty())
                    && jcode_harness_api::transcript::confirms_input(display_role.as_deref())
            })
            .map(str::to_owned);
        frames.push(ServerFrame::event(ApiEvent::SoftInterruptInjected {
            session_id: self.session(),
            content,
            client_ids,
            point: event["point"].as_str().unwrap_or("").to_string(),
            tools_skipped: event["tools_skipped"].as_u64().map(|n| n as u32),
            display_role,
        }));
        frames
    }

    pub(super) fn soft_interrupts_cancelled_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let Some(api_id) = self.take_simple(id, SimpleKind::SoftInterruptCancel) else {
            return vec![];
        };
        let strings = |key: &str| -> Vec<String> {
            event[key].as_array().map_or_else(Vec::new, |ids| {
                ids.iter()
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect()
            })
        };
        vec![ServerFrame::reply(
            api_id,
            ApiEvent::SoftInterruptsCancelled {
                cancelled: strings("cancelled"),
                not_queued: strings("not_queued"),
            },
        )]
    }

    pub(super) fn background_tool_result_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let Some(api_id) = self.take_simple(id, SimpleKind::BackgroundTool) else {
            return vec![];
        };
        vec![ServerFrame::reply(
            api_id,
            ApiEvent::BackgroundToolResult {
                moved: event["moved"].as_bool().unwrap_or(false),
                tool_call_id: event["tool_call_id"].as_str().map(str::to_string),
                tool_name: event["tool_name"].as_str().map(str::to_string),
            },
        )]
    }
}
