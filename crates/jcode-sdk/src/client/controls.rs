// Purpose: Apply model, context, environment, retention, applet and background tool controls.
// Invariants: Context cap changes return the effective budget. Targeted cancellation preserves client IDs.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/controls.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/controls.rs
// ├── crates/jcode-sdk/src/client.rs
// └── crates/jcode-sdk/src/sdk_tests/parity.rs
use super::*;

impl JcodeClient {
    /// Switch the session to a different model. `model` is an id from
    /// `list_models`.
    pub fn set_model(&self, session_id: &str, model: &str) -> Result<()> {
        self.request_ok(ApiRequest::SetModel {
            session_id: session_id.to_string(),
            model: model.to_string(),
        })
        .map(drop)
    }

    /// Override the context budget. None or zero clears it. Returns the
    /// authoritative effective budget after applying the override.
    pub fn set_context_cap(
        &self,
        session_id: &str,
        max_context_tokens: Option<usize>,
    ) -> Result<usize> {
        match self
            .request_ok(ApiRequest::SetContextCap {
                session_id: session_id.to_string(),
                max_context_tokens,
            })?
            .event
        {
            ApiEvent::ContextCapChanged {
                effective_budget, ..
            } => Ok(effective_budget),
            other => Err(unexpected("context_cap_changed", &other)),
        }
    }

    /// Set how much the model deliberates before answering. The accepted set
    /// is per-provider, so this takes a string rather than a union that would
    /// go stale.
    pub fn set_reasoning_effort(&self, session_id: &str, effort: &str) -> Result<()> {
        self.request_ok(ApiRequest::SetReasoningEffort {
            session_id: session_id.to_string(),
            effort: effort.to_string(),
        })
        .map(drop)
    }

    /// Schedule compaction of the transcript so far, freeing context. Not
    /// synchronous: returning means the request was accepted.
    pub fn compact(&self, session_id: &str) -> Result<String> {
        match self
            .request_ok(ApiRequest::Compact {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::Compacted { message, .. } => Ok(message),
            other => Err(unexpected("compacted", &other)),
        }
    }

    /// Set a session's title. `None` restores the generated one.
    pub fn rename_session(&self, session_id: &str, title: Option<String>) -> Result<()> {
        self.request_ok(ApiRequest::RenameSession {
            session_id: session_id.to_string(),
            title,
        })
        .map(drop)
    }

    /// Replace the session's process-local environment overlay. Empty clears it.
    pub fn set_session_env(
        &self,
        session_id: &str,
        env: std::collections::HashMap<String, String>,
    ) -> Result<()> {
        self.request_ok(ApiRequest::SetSessionEnv {
            session_id: session_id.to_string(),
            env,
        })
        .map(drop)
    }

    /// Bookmark or unbookmark a session. A label also becomes its title.
    pub fn set_session_saved(
        &self,
        session_id: &str,
        saved: bool,
        label: Option<String>,
    ) -> Result<()> {
        self.request_ok(ApiRequest::SetSessionSaved {
            session_id: session_id.to_string(),
            saved,
            label,
        })
        .map(drop)
    }

    /// Report a user action in an agent applet instance.
    pub fn applet_action(
        &self,
        session_id: &str,
        instance: &str,
        action: jcode_applet_types::Action,
        state: serde_json::Value,
        source_key: Option<String>,
    ) -> Result<()> {
        self.request_ok(ApiRequest::AppletAction {
            session_id: session_id.to_string(),
            instance: instance.to_string(),
            action,
            state,
            source_key,
        })
        .map(drop)
    }

    /// Close an agent applet instance. The agent is not woken.
    pub fn close_applet(&self, session_id: &str, instance: &str) -> Result<()> {
        self.request_ok(ApiRequest::CloseApplet {
            session_id: session_id.to_string(),
            instance: instance.to_string(),
        })
        .map(drop)
    }

    /// Restore the history the last `rewind` removed.
    pub fn rewind_undo(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::RewindUndo {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    /// Drop soft interrupts that are queued but not yet delivered.
    pub fn cancel_soft_interrupts(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::CancelSoftInterrupts {
            session_id: session_id.to_string(),
            client_ids: None,
        })
        .map(drop)
    }

    /// Take back specific queued soft interrupts by `client_id`.
    ///
    /// Returns `(cancelled, not_queued)`. The server decides against injection
    /// atomically, so an id in `cancelled` was never seen by the model, and an
    /// id in `not_queued` was already delivered (or never queued).
    pub fn cancel_soft_interrupts_by_id(
        &self,
        session_id: &str,
        client_ids: &[&str],
    ) -> Result<(Vec<String>, Vec<String>)> {
        let request = ApiRequest::CancelSoftInterrupts {
            session_id: session_id.to_string(),
            client_ids: Some(client_ids.iter().map(|id| id.to_string()).collect()),
        };
        match self.request_ok(request)?.event {
            ApiEvent::SoftInterruptsCancelled {
                cancelled,
                not_queued,
            } => Ok((cancelled, not_queued)),
            other => Err(unexpected("soft_interrupts_cancelled", &other)),
        }
    }

    /// Take back one queued soft interrupt. `true` means it was removed before
    /// the model saw it, `false` that it was already delivered (or unknown).
    pub fn cancel_soft_interrupt(&self, session_id: &str, client_id: &str) -> Result<bool> {
        self.cancel_soft_interrupts_by_id(session_id, &[client_id])
            .map(|(cancelled, _)| !cancelled.is_empty())
    }

    /// Move the running tool call to the background (the TUI's Alt+B).
    pub fn background_tool(&self, session_id: &str) -> Result<()> {
        self.background_tool_result(session_id).map(drop)
    }

    /// Move the running tool call to the background and report what moved.
    ///
    /// Returns `(moved, tool_call_id)`. A server without the
    /// `background_tool_result` capability answers only `Ok`, reported here as
    /// `(false, None)` even if a tool was moved.
    pub fn background_tool_result(&self, session_id: &str) -> Result<(bool, Option<String>)> {
        match self
            .request_ok(ApiRequest::BackgroundTool {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::BackgroundToolResult {
                moved,
                tool_call_id,
                ..
            } => Ok((moved, tool_call_id)),
            _ => Ok((false, None)),
        }
    }
}
