// Purpose: Validate attachment and capability requirements and route client requests to local replies or daemon actions.
// Invariants: A pending subscribe permits pipelining. Wrong-session controls are refused before forwarding and outbound IDs track their completion barriers.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate/session_files.rs
// ├── crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/creation_policy.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/api_routing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/context_cap.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/retention.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/rewind_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/tool_controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests_additional_tests.rs
// └── crates/jcode-harness-api-server/src/user_response_capability_tests.rs

use super::*;

/// Default tail length for lightweight `peek_session` previews.
const PEEK_LIMIT: u64 = 12;

/// Requests requiring attachment; stored-record peek/list requests are exempt.
const REQUIRES_ATTACH: &[&str] = &[
    "runtime_command",
    "detach_session",
    "configure_tools",
    "list_tools",
    "tool_result",
    "send_message",
    "cancel",
    "soft_interrupt",
    "cancel_soft_interrupts",
    "background_tool",
    "clear",
    "rewind",
    "rewind_undo",
    "list_rewind_checkpoints",
    "rewind_checkpoint",
    "get_history",
    "list_models",
    "set_model",
    "set_context_cap",
    "set_reasoning_effort",
    "compact",
    "rename_session",
    "set_session_env",
    "set_session_saved",
    "get_runtime_info",
    "fork_session",
    "transfer_session",
    "read_file",
    "find_files",
    "search_text",
    "file_status",
];

impl BridgeState {
    /// Translate one API request (raw JSON) into outbound actions.
    pub fn api_request_to_legacy(&mut self, request: &Value) -> Vec<Outbound> {
        let outbound = self.translate_request(request);
        for action in &outbound {
            if let Outbound::Legacy(value) = action
                && matches!(value["type"].as_str(), Some("state" | "get_history"))
                && let Some(id) = value["id"].as_u64()
            {
                self.pending_activity_snapshots
                    .insert(id, self.activity_version);
            }
            if let Outbound::Legacy(value) = action
                && matches!(
                    value["type"].as_str(),
                    Some(
                        "subscribe"
                            | "clear"
                            | "prepare_disconnect"
                            | "notify_auth_changed"
                            | "applet_action"
                            | "close_applet"
                            | "invalidate_openai_usage"
                            | "invalidate_anthropic_usage"
                    )
                )
                && let Some(id) = value["id"].as_u64()
            {
                self.pending_control_done_ids.insert(id);
            }
        }
        outbound
    }

    fn translate_request(&mut self, request: &Value) -> Vec<Outbound> {
        let api_id = request["id"].as_u64().unwrap_or(0);
        let req = request["req"].as_str().unwrap_or("");

        // Stateful requests only mean something once this connection is
        // attached. Forwarding one before then is not merely useless: the
        // daemon answers "Client must Subscribe with a working_dir before
        // sending stateful requests" and *closes the connection*, so a client
        // that mistypes a session id loses every other session it was
        // streaming, and the SDK reports a bare EPIPE. Answer locally instead,
        // with the code that actually says what went wrong.
        // `pending_attach_id` means a subscribe is already on the wire, so the
        // daemon will have a session by the time this arrives: a client that
        // pipelines `create_session` and `send_message` without awaiting must
        // still work. Only a connection that never asked to attach is refused.
        if self.session_id.is_none()
            && self.pending_attach_id.is_none()
            && REQUIRES_ATTACH.contains(&req)
        {
            let requested = request["session_id"].as_str().unwrap_or("");
            return vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::UnknownSession,
                    message: if requested.is_empty() {
                        format!(
                            "`{req}` needs an attached session; call create_session or attach_session first"
                        )
                    } else {
                        format!(
                            "not attached to session `{requested}`; call attach_session first (it is not attached, or does not exist)"
                        )
                    },
                },
            ))];
        }

        // A request naming a session other than the attached one would be
        // silently applied to the attached session, because the legacy
        // protocol has no session field: `clear` on a typo'd id would wipe the
        // wrong transcript. Refuse rather than destroy the wrong thing.
        if let Some(attached) = self.session_id.as_deref()
            && REQUIRES_ATTACH.contains(&req)
            && let Some(requested) = request["session_id"].as_str()
            && !requested.is_empty()
            && requested != attached
        {
            return vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::UnknownSession,
                    message: format!(
                        "this connection is attached to `{attached}`, not `{requested}`; attach to it first or use another connection"
                    ),
                },
            ))];
        }

        if req == "runtime_command" {
            if !self.runtime_commands_supported {
                return Self::error_reply(
                    api_id,
                    ErrorCode::UnknownRequest,
                    "The connected daemon does not support structured commands. Updating Desktop alone does not replace a running daemon. When active work has finished, update Jcode on the runtime host, then run `jcode server reload` for a state-preserving upgrade and reconnect Desktop. Do not stop or kill the daemon while sessions are active.",
                );
            }
            let parsed = serde_json::from_value::<jcode_harness_api::ApiRequest>(request.clone());
            let Ok(jcode_harness_api::ApiRequest::RuntimeCommand {
                command,
                args,
                session_id,
            }) = parsed
            else {
                return Self::error_reply(
                    api_id,
                    ErrorCode::InvalidRequest,
                    "Invalid runtime command request",
                );
            };
            if session_id.is_empty() {
                return Self::error_reply(
                    api_id,
                    ErrorCode::InvalidRequest,
                    "session_id must not be empty",
                );
            }
            let id = self.legacy_id();
            self.pending_simple
                .push((id, api_id, SimpleKind::RuntimeCommand));
            return vec![Outbound::Legacy(
                json!({"type": "runtime_command", "id": id, "command": command, "args": args}),
            )];
        }
        if matches!(req, "configure_tools" | "list_tools" | "tool_result") {
            // Validate the typed surface even though this bridge accepts raw JSON.
            // Never coerce a malformed result/configuration into a valid mutation.
            if let Err(error) =
                serde_json::from_value::<jcode_harness_api::ApiRequest>(request.clone())
            {
                return Self::error_reply(api_id, ErrorCode::InvalidRequest, &error.to_string());
            }
            if request["session_id"].as_str().is_none_or(str::is_empty) {
                return Self::error_reply(
                    api_id,
                    ErrorCode::InvalidRequest,
                    "session_id must not be empty",
                );
            }
            if let Some((_, _, Some(target))) = &self.pending_attach_id
                && self.session_id.is_none()
                && request["session_id"].as_str() != Some(target.as_str())
            {
                return Self::error_reply(
                    api_id,
                    ErrorCode::UnknownSession,
                    "request does not match the pending attachment",
                );
            }
            if !self.session_tools_supported {
                return Self::error_reply(
                    api_id,
                    ErrorCode::UnknownRequest,
                    "daemon does not advertise the session_tools capability",
                );
            }
            let id = self.legacy_id();
            let mut legacy = json!({"type": req, "id": id});
            match req {
                "configure_tools" => legacy["tools"] = request["tools"].clone(),
                "tool_result" => {
                    legacy["call_id"] = request["call_id"].clone();
                    legacy["output"] = request["output"].clone();
                    if let Some(error) = request.get("error") {
                        legacy["error"] = error.clone();
                    }
                }
                _ => {}
            }
            self.pending_simple.push((
                id,
                api_id,
                if req == "list_tools" {
                    SimpleKind::Tools
                } else {
                    SimpleKind::ToolControl
                },
            ));
            return vec![Outbound::Legacy(legacy)];
        }

        match req {
            "archive_session" => Self::archive_session_request(api_id, request),
            "restore_session" => Self::restore_session_request(api_id, request),
            "set_retention_policy" => Self::set_retention_policy_request(api_id, request),
            "create_session" | "attach_session" => self.subscribe_request(api_id, request, req),
            "send_message" => self.send_message_request(api_id, request),
            "fork_session" => {
                self.owns_attachment = false;
                let id = self.legacy_id();
                self.pending_fork_id = Some((id, api_id));
                vec![Outbound::Legacy(json!({"type": "split", "id": id}))]
            }
            "transfer_session" => {
                self.owns_attachment = false;
                let id = self.legacy_id();
                self.pending_fork_id = Some((id, api_id));
                vec![Outbound::Legacy(json!({"type": "transfer", "id": id}))]
            }
            "cancel" => {
                let id = self.legacy_id();
                self.pending_simple.push((id, api_id, SimpleKind::Ok));
                vec![Outbound::Legacy(json!({"type": "cancel", "id": id}))]
            }
            "soft_interrupt" => self.soft_interrupt_request(api_id, request),
            "clear" => {
                let id = self.legacy_id();
                self.pending_simple.push((id, api_id, SimpleKind::OkOnDone));
                vec![Outbound::Legacy(json!({"type": "clear", "id": id}))]
            }
            "rewind" => {
                let id = self.legacy_id();
                self.pending_simple
                    .push((id, api_id, SimpleKind::OkOnHistory));
                vec![Outbound::Legacy(json!({
                    "type": "rewind",
                    "id": id,
                    "message_index": request["message_index"].as_u64().unwrap_or(1),
                }))]
            }
            "list_rewind_checkpoints" | "rewind_checkpoint" => {
                self.rewind_request(request, req, api_id)
            }
            "get_history" => {
                let id = self.legacy_id();
                self.pending_simple.push((id, api_id, SimpleKind::History));
                vec![Outbound::Legacy(json!({"type": "get_history", "id": id}))]
            }
            // Answered from the stored record rather than the daemon: the
            // legacy protocol can only speak about the attached session, and
            // attaching to a session merely to read it would disturb the very
            // thing being previewed.
            "peek_session" => {
                let session_id = request["session_id"].as_str().unwrap_or("");
                let limit = request["limit"].as_u64().unwrap_or(PEEK_LIMIT) as usize;
                vec![Outbound::Reply(ServerFrame::reply(
                    api_id,
                    ApiEvent::History {
                        session_id: session_id.to_string(),
                        messages: Self::stored_tail(session_id, limit),
                        images: Vec::new(),
                    },
                ))]
            }
            // Answered locally before attach. The daemon treats `ping` as a
            // "lightweight control" request: when it arrives as the first
            // frame on a connection it is answered and the connection is then
            // closed, which would tear down the client's whole session. A
            // liveness probe must never cost the caller its connection, and
            // reaching the bridge already proves the socket is alive.
            "ping" if self.session_id.is_none() => {
                vec![Outbound::Reply(ServerFrame::reply(api_id, ApiEvent::Pong))]
            }
            "ping" => {
                let id = self.legacy_id();
                self.pending_simple.push((id, api_id, SimpleKind::Ping));
                vec![Outbound::Legacy(json!({"type": "ping", "id": id}))]
            }
            "list_sessions" => self.list_sessions(api_id, request),
            // Answered from the cached catalog. The daemon pushes it on attach
            // and on every change, so asking again would add a round trip to
            // an interaction (opening a picker) that must feel instant.
            "list_models" => self.list_models_request(api_id),
            "get_runtime_info" => self.get_runtime_info_request(api_id),
            "notify_auth_changed" => self.notify_auth_changed_request(api_id, request),
            "invalidate_usage" => self.invalidate_usage_request(api_id, request),
            "set_api_key" | "clear_api_key" => self.api_key_request(api_id, request, req),
            "read_file" => Self::read_file_request(api_id, request),
            "find_files" => Self::find_files_request(api_id, request),
            "search_text" => Self::search_text_request(api_id, request),
            "get_todo_state" => Self::get_todo_state_request(api_id, request),
            "ack_todo_follow_up" => Self::ack_todo_follow_up_request(api_id, request),
            "file_status" => Self::file_status_request(api_id, request),
            "set_context_cap" => self.set_context_cap_request(api_id, request),
            "set_model" => self.set_model_request(api_id, request),
            "set_reasoning_effort" => self.set_reasoning_effort_request(api_id, request),
            "compact" => {
                let id = self.legacy_id();
                self.pending_simple.push((id, api_id, SimpleKind::Compact));
                vec![Outbound::Legacy(json!({"type": "compact", "id": id}))]
            }
            "rename_session" => self.rename_session_request(api_id, request),
            "applet_action" | "close_applet" => self.applet_request(api_id, request, req),
            "set_session_env" => self.set_session_env_request(api_id, request),
            "set_session_saved" => self.set_session_saved_request(api_id, request),
            "rewind_undo" => {
                let id = self.legacy_id();
                self.pending_simple
                    .push((id, api_id, SimpleKind::OkOnHistory));
                vec![Outbound::Legacy(json!({"type": "rewind_undo", "id": id}))]
            }
            "cancel_soft_interrupts" => self.cancel_soft_interrupts_request(api_id, request),
            "background_tool" => {
                let id = self.legacy_id();
                let kind = if self.soft_interrupt_ids_supported {
                    SimpleKind::BackgroundTool
                } else {
                    SimpleKind::Ok
                };
                self.pending_simple.push((id, api_id, kind));
                vec![Outbound::Legacy(
                    json!({"type": "background_tool", "id": id}),
                )]
            }
            "detach_session" => {
                self.owns_attachment = false;
                let id = self.legacy_id();
                // Done is the release barrier. The daemon's initial Ack is
                // sent before it releases SDK callback ownership.
                self.pending_simple.push((id, api_id, SimpleKind::Detach));
                vec![Outbound::Legacy(
                    json!({"type": "prepare_disconnect", "id": id}),
                )]
            }
            "permission_response" => {
                // The legacy protocol does not surface permission prompts on
                // this path, so the bridge never emits `permission_request`
                // and there is nothing for a response to answer. Say that,
                // rather than "not supported", which reads like a bug the
                // caller should work around. Clients discover this up front
                // via the absence of the `permissions` capability in `hello`.
                vec![Outbound::Reply(ServerFrame::reply(
                    api_id,
                    ApiEvent::Error {
                        code: ErrorCode::InvalidRequest,
                        message: "this server does not issue permission prompts \
                                  (no `permissions` capability), so there is nothing to respond to"
                            .into(),
                    },
                ))]
            }
            other => vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::UnknownRequest,
                    message: format!("unknown request: {other}"),
                },
            ))],
        }
    }
}
