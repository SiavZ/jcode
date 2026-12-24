// Purpose: Decode tool lists and callbacks and frame execution and output events.
// Invariants: Callbacks require the attached session. Output chunks respect UTF-8 boundaries and negotiated delta support.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs

use super::*;

impl BridgeState {
    pub(super) fn tools_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let Some(api_id) = self.take_simple(id, SimpleKind::Tools) else {
            return vec![];
        };
        let reply = match serde_json::from_value(event["tools"].clone()) {
            Ok(tools) => ApiEvent::Tools {
                session_id: self.session(),
                tools,
            },
            Err(error) => ApiEvent::Error {
                code: ErrorCode::Internal,
                message: format!("invalid daemon tools response: {error}"),
            },
        };
        vec![ServerFrame::reply(api_id, reply)]
    }

    pub(super) fn tool_call_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        // A custom call is an execution request, not a tool-start update.
        // Do not manufacture empty identifiers from malformed events.
        let (Some(call_id), Some(name), Some(input), Some(session_id)) = (
            event["call_id"].as_str(),
            event["name"].as_str(),
            event.get("input"),
            event["session_id"].as_str(),
        ) else {
            return vec![];
        };
        // The callback owner may have switched attachments since this
        // event was queued. Never run another session's input using
        // the newly attached session's handler.
        if self.session_id.as_deref() != Some(session_id) {
            return vec![];
        }
        vec![ServerFrame::event(ApiEvent::ToolCall {
            session_id: session_id.to_string(),
            call_id: call_id.to_string(),
            name: name.to_string(),
            input: input.clone(),
        })]
    }

    pub(super) fn tool_exec_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let mut frames = self.finish_text();
        frames.push(ServerFrame::event(ApiEvent::ToolExec {
            session_id: self.session(),
            call_id: event["id"].as_str().unwrap_or("").to_string(),
            name: event["name"].as_str().unwrap_or("").to_string(),
        }));
        frames
    }

    pub(super) fn tool_done_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let mut output = event["output"].as_str().unwrap_or("");
        let call_id = event["id"].as_str().unwrap_or("");
        let mut frames = Vec::new();
        // 8 KiB of UTF-8 stays below 48 KiB even if every byte needs
        // six-byte JSON escaping. Never split a Unicode scalar.
        const LIMIT: usize = 8192;
        while self.supports_tool_output_delta && output.len() > LIMIT {
            let (prefix, rest) = output.split_at(output.floor_char_boundary(LIMIT));
            frames.push(ServerFrame::event(ApiEvent::ToolOutputDelta {
                session_id: self.session(),
                call_id: call_id.into(),
                delta: prefix.into(),
            }));
            output = rest;
        }
        frames.push(ServerFrame::event(ApiEvent::ToolDone {
            session_id: self.session(),
            call_id: call_id.into(),
            name: event["name"].as_str().unwrap_or("").to_string(),
            output: output.into(),
            error: event["error"].as_str().map(str::to_string),
        }));
        frames
    }
}
