// Purpose: Construct subscribe, state and catalog actions for creation or attachment.
// Invariants: Only creation supplies directory and prompt overrides. Subscribe precedes both correlated probes.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/creation_policy.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/requests.rs

use super::*;

impl BridgeState {
    pub(super) fn subscribe_request(
        &mut self,
        api_id: u64,
        request: &Value,
        req: &str,
    ) -> Vec<Outbound> {
        let ceiling = match self.creation_ceiling(req, request) {
            Ok(ceiling) => ceiling,
            Err(message) => {
                return Self::error_reply(api_id, ErrorCode::InvalidRequest, message);
            }
        };
        let id = self.legacy_id();
        self.owns_attachment = req == "create_session"
            && self.session_id.is_none()
            && self.pending_attach_id.is_none();
        let state_id = self.legacy_id();
        let catalog_id = self.legacy_id();
        let requested_session = (req == "attach_session")
            .then(|| request["session_id"].as_str().map(str::to_string))
            .flatten();
        self.pending_mcp_ready.clear();
        self.pending_recovery_history = Some((id, requested_session.clone()));
        self.pending_attach_id = Some((state_id, api_id, requested_session));
        self.pending_attach_subscribe_id = Some(id);
        self.pending_model_probe = Some(catalog_id);
        self.pending_create_dir = None;
        let mut subscribe = json!({
            "type": "subscribe",
            "id": id,
            "supports_pdf_panels": true,
            "supports_user_response": self.supports_user_response,
            // API clients have no account-router countdown of their
            // own, so the daemon switches pool accounts and retries
            // usage-limited turns for them, like the TUI does.
            "supports_server_failover": true,
            "supports_turn_identity": true,
        });
        // Mobile sockets disappear when the OS suspends the app or
        // changes networks. The daemon must own their session lifetime.
        // Preserve the existing desktop and unknown SDK client policy.
        if self.client_name.as_deref().is_some_and(|name| {
            matches!(name.split('/').next(), Some("jcode-ios" | "jcode-android"))
        }) {
            subscribe["continue_on_disconnect"] = json!(true);
        }
        if self.crash_on_disconnect {
            subscribe["crash_on_disconnect"] = json!(true);
        }
        if let Some(name) = self.client_name.as_deref().filter(|n| !n.is_empty()) {
            subscribe["client_name"] = json!(name);
        }
        // Sessions rooted inside a jcode checkout are self-dev
        // sessions: the daemon only enables the self-dev tools and
        // prompt when the subscribe says so, and a client that opens
        // the repo without saying so gets an agent that cannot build
        // the very app it is running in.
        if req == "create_session" {
            if let Some(names) = ceiling {
                subscribe["tool_allowlist"] = json!(names);
            }
            if let Some(prompt) = request["system_prompt"].as_str() {
                subscribe["system_prompt"] = json!(prompt);
            }
            let working_dir = request["working_dir"]
                .as_str()
                .map(str::to_string)
                .or_else(|| match std::env::current_dir() {
                    Ok(dir) => Some(dir.display().to_string()),
                    Err(_) => None,
                });
            subscribe["working_dir"] = json!(working_dir);
            self.pending_create_dir = working_dir.clone();
            if working_dir
                .as_deref()
                .is_some_and(Self::path_is_inside_jcode_repo)
            {
                subscribe["selfdev"] = json!(true);
            }
        } else if let Some(target) = request["session_id"].as_str() {
            // The daemon owns both live and persisted session roots.
            // Empty panels have no file yet, and a cached disk cwd may
            // be older than the live Agent. Never override either with
            // the bridge's process cwd just to bootstrap attachment.
            subscribe["target_session_id"] = json!(target);
            if self.require_live {
                subscribe["require_live"] = json!(true);
            }
        }
        // The daemon assigns the session during subscribe but reports
        // the id via `state`, so chase the subscribe with get_state.
        // The model identity arrives the same way, via the catalog
        // reply, so ask for it now rather than making the client poll.
        vec![
            Outbound::Legacy(subscribe),
            Outbound::Legacy(json!({"type": "state", "id": state_id})),
            Outbound::Legacy(
                json!({"type": "get_model_catalog", "id": catalog_id, "subscribe_usage_updates": true}),
            ),
        ]
    }

    /// True when `path`, or any ancestor, looks like a jcode source checkout.
    ///
    /// Matched by content (a workspace manifest next to the crates directory)
    /// rather than by name, so a clone in any directory is recognised.
    fn path_is_inside_jcode_repo(path: &str) -> bool {
        let mut current = Some(std::path::Path::new(path));
        while let Some(dir) = current {
            if dir.join("Cargo.toml").is_file() && dir.join("crates/jcode-base").is_dir() {
                return true;
            }
            current = dir.parent();
        }
        false
    }
}
