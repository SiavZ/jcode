// Purpose: Translate session edits and applet commands and handle local todo reads and acknowledgments.
// Invariants: Fallible daemon edits await completion. Todo effects require a safe session ID and typed payload.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/requests.rs

use super::*;

impl BridgeState {
    pub(super) fn applet_request(
        &mut self,
        api_id: u64,
        request: &Value,
        req: &str,
    ) -> Vec<Outbound> {
        let session_id = request["session_id"]
            .as_str()
            .filter(|sid| !sid.is_empty())
            .map(str::to_string)
            .or_else(|| self.session_id.clone());
        let instance = request["instance"].as_str().unwrap_or("");
        let (Some(session_id), false) = (session_id, instance.is_empty()) else {
            return Self::error_reply(
                api_id,
                ErrorCode::InvalidRequest,
                "session_id and instance are required",
            );
        };
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::OkOnDone));
        let mut out = json!({
            "type": req,
            "id": id,
            "session_id": session_id,
            "instance": instance,
        });
        if req == "applet_action" {
            if !request["action"].is_object() {
                self.pending_simple.pop();
                return Self::error_reply(
                    api_id,
                    ErrorCode::InvalidRequest,
                    "applet_action requires an action object",
                );
            }
            out["action"] = request["action"].clone();
            out["state"] = request.get("state").cloned().unwrap_or(json!({}));
            if let Some(key) = request["source_key"].as_str() {
                out["source_key"] = json!(key);
            }
        }
        vec![Outbound::Legacy(out)]
    }

    pub(super) fn rename_session_request(&mut self, api_id: u64, request: &Value) -> Vec<Outbound> {
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::OkOnDone));
        let mut rename = json!({"type": "rename_session", "id": id});
        // An absent title clears it and restores the generated one, so
        // null and "" must stay distinguishable on the wire.
        if let Some(title) = request["title"].as_str() {
            rename["title"] = json!(title);
        }
        vec![Outbound::Legacy(rename)]
    }

    pub(super) fn set_session_env_request(
        &mut self,
        api_id: u64,
        request: &Value,
    ) -> Vec<Outbound> {
        let valid = request
            .get("env")
            .and_then(Value::as_object)
            .is_some_and(|env| env.values().all(Value::is_string));
        if !valid {
            return Self::error_reply(
                api_id,
                ErrorCode::InvalidRequest,
                "set_session_env requires an env object containing string values",
            );
        }
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::OkOnDone));
        vec![Outbound::Legacy(json!({
            "type": "set_session_env", "id": id, "env": request["env"].clone()
        }))]
    }

    pub(super) fn set_session_saved_request(
        &mut self,
        api_id: u64,
        request: &Value,
    ) -> Vec<Outbound> {
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::OkOnDone));
        let mut save = json!({
            "type": "set_session_saved",
            "id": id,
            "saved": request["saved"].as_bool().unwrap_or(true),
        });
        if let Some(label) = request["label"].as_str() {
            save["label"] = json!(label);
        }
        vec![Outbound::Legacy(save)]
    }

    pub(super) fn get_todo_state_request(api_id: u64, request: &Value) -> Vec<Outbound> {
        let session_id = request["session_id"].as_str().unwrap_or("");
        match Self::todo_home(session_id) {
            Ok(home) => vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::TodoState {
                    session_id: session_id.to_string(),
                    state: jcode_todo_policy::store::load_snapshot(&home, session_id),
                },
            ))],
            Err((code, message)) => Self::error_reply(api_id, code, &message),
        }
    }

    pub(super) fn ack_todo_follow_up_request(api_id: u64, request: &Value) -> Vec<Outbound> {
        let session_id = request["session_id"].as_str().unwrap_or("");
        let effects: jcode_todo_policy::TodoEffects =
            match serde_json::from_value(request["effects"].clone()) {
                Ok(effects) => effects,
                Err(error) => {
                    return Self::error_reply(
                        api_id,
                        ErrorCode::InvalidRequest,
                        &format!("invalid effects: {error}"),
                    );
                }
            };
        let result = Self::todo_home(session_id).and_then(|home| {
            jcode_todo_policy::store::apply_effects(&home, session_id, effects)
                .map_err(|error| (ErrorCode::Internal, error.to_string()))
        });
        match result {
            Ok(()) => vec![Outbound::Reply(ServerFrame::reply(api_id, ApiEvent::Ok))],
            Err((code, message)) => Self::error_reply(api_id, code, &message),
        }
    }

    /// Jcode home for a todo-state request, rejecting ids unsafe for a path.
    fn todo_home(session_id: &str) -> Result<std::path::PathBuf, (ErrorCode, String)> {
        if !jcode_todo_policy::store::is_safe_session_id(session_id) {
            return Err((ErrorCode::InvalidRequest, "invalid session_id".to_string()));
        }
        Self::jcode_home().ok_or_else(|| (ErrorCode::Internal, "no jcode home".to_string()))
    }
}
