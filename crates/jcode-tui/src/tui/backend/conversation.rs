// Purpose: Send prompts, runtime commands, history, usage, focus and rewind requests.
// Invariants: Correlate control replies, revoke stale session capabilities and gate optional requests on server support.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend_cloud.rs
// ├── crates/jcode-tui/src/tui/backend_poll_policy.rs
// ├── crates/jcode-tui/src/tui/backend_protocol_io.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_rewind.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/event_state.rs
// ├── crates/jcode-tui/src/tui/backend/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/backend/tests/controls.rs
// ├── crates/jcode-tui/src/tui/backend/tests/frames.rs
// └── crates/jcode-tui/src/tui/backend_tests.rs
use super::*;

impl RemoteConnection {
    /// Send a message to the server
    /// Send a message to the server and return the request ID
    pub async fn send_message(&mut self, content: String) -> Result<u64> {
        self.send_message_with_images_and_reminder(content, vec![], None)
            .await
    }

    /// Execute a daemon-owned command without submitting a conversation turn.
    pub async fn runtime_command(&mut self, command: &str, args: Vec<String>) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::RuntimeCommand {
            id,
            command: command.to_string(),
            args,
        })
        .await?;
        self.pending_runtime_commands.insert(id);
        Ok(id)
    }

    /// Stop a spawned agent with the swarm tool's request. The reply is
    /// settled like a runtime command so it never ends a turn.
    pub async fn stop_swarm_member(&mut self, target_session: String) -> Result<u64> {
        let session_id = self
            .session_id()
            .ok_or_else(|| anyhow::anyhow!("no session yet"))?
            .to_string();
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::CommStop {
            id,
            session_id,
            target_session,
            force: None,
        })
        .await?;
        self.pending_runtime_commands.insert(id);
        Ok(id)
    }

    /// Deliver directly to a worker while the parent keeps processing.
    pub async fn message_swarm_member(&mut self, target: String, message: String) -> Result<u64> {
        let from_session = self
            .session_id()
            .ok_or_else(|| anyhow::anyhow!("no session yet"))?
            .to_string();
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::CommMessage {
            id,
            from_session,
            message,
            to_session: Some(target),
            channel: None,
            delivery: Some(crate::protocol::CommDeliveryMode::Wake),
            wake: None,
            tldr: None,
            to_swarm: None,
            require_target: true,
        })
        .await?;
        self.pending_runtime_commands.insert(id);
        Ok(id)
    }

    /// Runtime failures share the Error wire variant with chat failures. Keep
    /// request ownership so the client can render them without ending a turn.
    pub fn finish_runtime_command(&mut self, id: u64) -> bool {
        self.pending_runtime_commands.remove(&id)
    }

    /// Clear the server-side conversation and replace it with a fresh session.
    pub async fn clear(&mut self) -> Result<u64> {
        let had_cloud_authority = self.cloud_authority.is_some()
            || self.jarvis_tools_configured
            || self.local_tools_request.is_some();
        self.revoke_cloud_authority();
        if had_cloud_authority {
            self.clear_local_tools().await?;
        }
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::Clear { id }).await?;
        Ok(id)
    }

    /// Send a message with images to the server and return the request ID
    pub async fn send_message_with_images(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
    ) -> Result<u64> {
        self.send_message_with_images_and_reminder(content, images, None)
            .await
    }

    pub async fn send_message_with_images_and_reminder(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
    ) -> Result<u64> {
        self.send_message_with_images_reminder_and_skill(content, images, system_reminder, None)
            .await
    }

    pub async fn send_message_with_images_reminder_and_skill(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
        active_skill: Option<String>,
    ) -> Result<u64> {
        self.send_message_with_origin(content, images, system_reminder, active_skill, false, None)
            .await
    }

    pub(crate) async fn send_message_with_origin(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
        active_skill: Option<String>,
        jarvis_voice: bool,
        typed: Option<bool>,
    ) -> Result<u64> {
        // Output token usage snapshots are cumulative within a single API call.
        // Reset per-call watermark before sending the next user request.
        self.reset_call_output_tokens_seen();

        let id = self.next_request_id;
        let request = Request::Message {
            id,
            jarvis_voice,
            content,
            images,
            system_reminder,
            active_skill,
            no_reply: false,
            typed,
        };
        self.next_request_id += 1;
        self.send_request(request).await?;
        Ok(id)
    }

    /// Request server reload
    pub async fn reload(&mut self) -> Result<()> {
        let request = Request::Reload {
            id: self.next_request_id,
            force: true,
        };
        self.next_request_id += 1;
        self.send_request(request).await
    }

    /// Ask the server to continue every live session that was interrupted and
    /// would auto-resume on a reload. Returns the request id so the client can
    /// correlate the `ResumeAllResult` event.
    pub async fn resume_all_sessions(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::ResumeAllSessions { id }).await?;
        Ok(id)
    }

    /// Refresh daemon usage after a client-side banked reset attempt.
    pub async fn invalidate_openai_usage(&mut self, account_label: Option<String>) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::InvalidateOpenAiUsage { id, account_label })
            .await?;
        Ok(id)
    }

    /// Refresh daemon usage and Claude cooldowns after a session-limit reset attempt.
    pub async fn invalidate_anthropic_usage(
        &mut self,
        account_label: Option<String>,
    ) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::InvalidateAnthropicUsage { id, account_label })
            .await?;
        Ok(id)
    }

    /// Re-request the session history payload from the server.
    ///
    /// Used by the client-side history-recovery watchdog: if the bootstrap
    /// `History` event never arrives after a (re)connect (e.g. it was dropped
    /// during a reload handoff, or the server was momentarily busy), the client
    /// would otherwise be stuck forever on "loading session…" with every prompt
    /// gated behind `has_loaded_history()`. Sending a fresh `GetHistory` lets the
    /// server resend the payload so the session can recover without a `/restart`.
    pub async fn request_history(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::GetHistory { id }).await?;
        Ok(id)
    }

    /// Fetch the attached session's current todo card from the daemon.
    pub async fn request_todos(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::GetTodos { id }).await?;
        Ok(id)
    }

    /// Ask the server what it supports. Its Pong carries the capability list.
    pub async fn request_capabilities(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::Ping { id }).await?;
        Ok(id)
    }

    /// Record the capability list from a Pong. Stream keepalive Pongs carry
    /// none and must not clear what the server already advertised.
    pub fn note_server_capabilities(&mut self, capabilities: &[String]) {
        if !capabilities.is_empty() {
            self.server_accepts_video = Some(
                capabilities
                    .iter()
                    .any(|capability| capability == crate::protocol::VIDEO_INPUT_CAPABILITY),
            );
        }
        if capabilities
            .iter()
            .any(|capability| capability == crate::protocol::CLIENT_FOCUS_CAPABILITY)
        {
            self.server_accepts_focus = true;
        }
        self.server_accepts_compact_focus |= capabilities
            .iter()
            .any(|capability| capability == crate::protocol::COMPACT_FOCUS_CAPABILITY);
        self.server_accepts_rewind |= capabilities
            .iter()
            .any(|capability| capability == "rewind_checkpoints");
    }

    pub(crate) fn video_send_error(&self, images: &[(String, String)]) -> Option<&'static str> {
        if self.server_accepts_video == Some(true)
            || !images.iter().any(|(mime, _)| mime.starts_with("video/"))
        {
            return None;
        }
        Some(if self.server_accepts_video.is_none() {
            "Waiting for the Jcode server to confirm video support. Try again once connected."
        } else {
            "This Jcode server cannot receive video. Update it and reconnect, or run /server-reload."
        })
    }

    pub(crate) fn video_capability_pending(&self) -> bool {
        self.server_accepts_video.is_none()
    }

    pub fn supports_rewind_checkpoints(&self) -> bool {
        self.server_accepts_rewind
    }

    /// Tell the server whether this window has focus, and whether an
    /// unfocused window is out of sight, once per change, so it can batch
    /// streamed text for sessions nobody is looking at. A no-op until the
    /// server has advertised support.
    pub async fn sync_focus(&mut self, focused: bool, hidden: bool) {
        let hidden = hidden && !focused;
        if !self.server_accepts_focus || self.reported_focus == Some((focused, hidden)) {
            return;
        }
        let id = self.next_request_id;
        self.next_request_id += 1;
        if self
            .send_request(Request::ClientFocus {
                id,
                focused,
                hidden,
            })
            .await
            .is_ok()
        {
            self.reported_focus = Some((focused, hidden));
        }
    }

    /// Ask the server for the fully route-expanded model catalog.
    ///
    /// The bootstrap `History` payload deliberately ships model *names* only
    /// (route expansion is expensive), and live bus catalog pushes are
    /// downgraded to names-only above a size cap. Without this request a client
    /// whose persisted catalog cache is missing or stale has nothing but
    /// placeholder "remote-catalog" rows in `/model`.
    pub async fn request_model_catalog(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::GetModelCatalog {
            id,
            subscribe_usage_updates: true,
        })
        .await?;
        Ok(id)
    }

    /// Request account quotas from the daemon, never from the render thread.
    /// The daemon shares in-flight fetches and applies provider retry backoff.
    pub async fn poll_account_usage(&mut self) -> Result<()> {
        self.poll_account_usage_for_focus(true, false).await
    }

    /// Periodic poll from the tick loop, paced by whether the window is focused.
    pub async fn poll_account_usage_for_focus(
        &mut self,
        focused: bool,
        recovery: bool,
    ) -> Result<()> {
        let now = Instant::now();
        let interval = account_usage_poll_interval(focused || recovery);
        if !account_usage_poll_due(self.last_account_usage_poll, now, interval) {
            return Ok(());
        }
        self.request_account_usage_now(recovery).await
    }

    /// Immediately request account quotas from the daemon (e.g. after `/usage`).
    pub async fn request_account_usage_now(&mut self, recovery: bool) -> Result<()> {
        // Throttle failed sends too, so a slow connection cannot flood retries.
        self.last_account_usage_poll = Some(Instant::now());
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::AccountUsage { id, recovery })
            .await
    }

    /// Resume a specific session by ID
    pub async fn resume_session(&mut self, session_id: &str) -> Result<u64> {
        if self.session_id.as_deref() != Some(session_id) {
            let had_cloud_authority = self.cloud_authority.is_some()
                || self.jarvis_tools_configured
                || self.local_tools_request.is_some();
            self.revoke_cloud_authority();
            if had_cloud_authority {
                self.clear_local_tools().await?;
            }
        }
        let id = self.next_request_id;
        let request = Request::ResumeSession {
            id,
            session_id: session_id.to_string(),
            client_instance_id: self.client_instance_id.clone(),
            client_has_local_history: false,
            allow_session_takeover: false,
            client_name: None,
        };
        self.next_request_id += 1;
        self.send_request(request).await?;
        // An explicit picker/workspace switch must accept the target's History
        // even when a SessionId event (or reload-time local restore) associated
        // this connection with the target before History arrived. Otherwise
        // `has_loaded_history` still describes the source session and the TUI
        // drops the target replay as a duplicate, leaving an orphan resume with
        // an empty transcript despite its intact persisted messages (#753).
        // History application replaces the display vector, so repeated payloads
        // remain idempotent rather than appending duplicate messages.
        self.has_loaded_history = false;
        Ok(id)
    }

    /// Request a wider compacted-history window for the active session.
    pub async fn get_compacted_history(
        &mut self,
        visible_messages: usize,
        recent_history: bool,
    ) -> Result<u64> {
        let id = self.next_request_id;
        let request = Request::GetCompactedHistory {
            id,
            visible_messages,
            recent_history,
        };
        self.next_request_id += 1;
        self.send_request(request).await?;
        Ok(id)
    }

    pub async fn list_rewind_checkpoints(&mut self) -> Result<u64> {
        anyhow::ensure!(
            self.server_accepts_rewind,
            "Server does not support checkpoint rewind"
        );
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::ListRewindCheckpoints { id })
            .await?;
        Ok(id)
    }

    pub async fn rewind_checkpoint(
        &mut self,
        checkpoint_id: String,
        mode: crate::protocol::RewindMode,
    ) -> Result<u64> {
        anyhow::ensure!(
            self.server_accepts_rewind,
            "Server does not support checkpoint rewind"
        );
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send_request(Request::RewindCheckpoint {
            id,
            checkpoint_id,
            mode,
        })
        .await?;
        // Conversation restores redeliver History before their completion.
        if mode.restores_conversation() {
            self.has_loaded_history = false;
        }
        Ok(id)
    }

    /// Ask the server to truncate the active session to a 1-based message index.
    pub async fn rewind(&mut self, message_index: usize) -> Result<u64> {
        let id = self.next_request_id;
        let request = Request::Rewind { id, message_index };
        self.next_request_id += 1;

        // The server responds by sending a fresh History payload for the same
        // session. Allow that payload to replace the current display state even
        // though this connection has already completed its initial bootstrap.
        self.has_loaded_history = false;
        self.send_request(request).await?;
        Ok(id)
    }

    /// Ask the server to undo the most recent rewind for the active session.
    pub async fn rewind_undo(&mut self) -> Result<u64> {
        let id = self.next_request_id;
        self.next_request_id += 1;

        // The server responds by sending a fresh History payload for the same
        // session. Allow that payload to replace the current display state.
        self.has_loaded_history = false;
        self.send_request(Request::RewindUndo { id }).await?;
        Ok(id)
    }
}
