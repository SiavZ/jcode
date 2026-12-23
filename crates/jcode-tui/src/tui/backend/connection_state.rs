// Purpose: Maintain remote session identity, history flags, tool tracking and replay test connections.
// Invariants: Invalidate screen and local tool state when the session changes. Preserve state on same-session updates.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_sources.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/clear_ack.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_integrity.rs
// ├── crates/jcode-tui/src/tui/app/tests/release_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_handoff.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend/event_state.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts_tests.rs
// ├── crates/jcode-tui/src/tui/backend/tests/controls.rs
// ├── crates/jcode-tui/src/tui/backend/tests/frames.rs
// ├── crates/jcode-tui/src/tui/backend_planning_tests.rs
// └── crates/jcode-tui/src/tui/backend_tests.rs
use super::*;

impl RemoteConnection {
    /// Get writer for sending requests
    pub fn writer(&self) -> Arc<Mutex<WriteHalf>> {
        Arc::clone(&self.writer)
    }

    /// Get session ID
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Create a dummy RemoteConnection for replay mode (no real server)
    #[cfg(test)]
    pub fn dummy() -> Self {
        let (a, b) = crate::transport::Stream::pair()
            .unwrap_or_else(|err| panic!("failed to create dummy socketpair for tests: {}", err));
        let (reader, writer) = a.into_split();
        Self {
            reader: BufReader::new(reader),
            writer: Arc::new(Mutex::new(writer)),
            outbound: std::sync::Mutex::new(None),
            outbound_pending: Default::default(),
            _dummy_peer: Some(b),
            session_id: None,
            cloud_authority: None,
            screen_feed: None,
            jarvis_tools_configured: false,
            local_tools_request: None,
            cloud_callbacks: Vec::new(),
            client_instance_id: None,
            next_request_id: 1,
            pending_runtime_commands: Default::default(),
            control_done_ids: Default::default(),
            deferred_events: Default::default(),
            request_timings: Default::default(),
            tool_diff: RemoteDiffTracker::default(),
            read_buffer: Vec::new(),
            read_buffer_scan_start: 0,
            #[cfg(test)]
            protocol_bytes_scanned: 0,
            has_loaded_history: false,
            server_accepts_focus: false,
            server_accepts_video: None,
            server_accepts_rewind: false,
            server_accepts_compact_focus: false,
            reported_focus: None,
            last_account_usage_poll: None,
            call_output_tokens_seen: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn take_dummy_peer(&mut self) -> Option<Stream> {
        self._dummy_peer.take()
    }

    /// Drop the dummy peer and wait until this end reads EOF, so the next write
    /// fails. A process another test thread is spawning holds a copy of the
    /// peer's descriptor until its exec, and until then writes still succeed.
    #[cfg(test)]
    pub(crate) fn close_dummy_peer(&mut self) {
        drop(self._dummy_peer.take().expect("dummy peer"));
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let fd = self.reader.get_ref().as_ref().as_raw_fd();
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut byte = 0u8;
            // SAFETY: peeks at most one byte into a local on a descriptor this connection owns.
            while unsafe {
                libc::recv(
                    fd,
                    (&raw mut byte).cast(),
                    1,
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            } != 0
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn next_request_id_for_test(&self) -> u64 {
        self.next_request_id
    }

    /// Set session ID
    pub fn set_session_id(&mut self, id: String) {
        if self.session_id.as_deref() != Some(id.as_str()) {
            self.stop_screen_context();
            self.jarvis_tools_configured = false;
            self.local_tools_request = None;
        }
        self.session_id = Some(id);
    }

    /// Check if history has been loaded
    pub fn has_loaded_history(&self) -> bool {
        self.has_loaded_history
    }

    /// Whether the socket reader already holds part of an inbound protocol
    /// frame. A history recovery request must not be sent in this state: the
    /// original response is in flight, and another request only queues another
    /// full copy behind it.
    pub fn has_buffered_inbound_frame(&self) -> bool {
        !self.read_buffer.is_empty()
    }

    /// Mark history as loaded
    pub fn mark_history_loaded(&mut self) {
        self.has_loaded_history = true;
    }

    /// Handle tool start - begin tracking for diff generation
    pub fn handle_tool_start(&mut self, id: &str, name: &str) {
        self.tool_diff.handle_tool_start(id, name);
    }

    /// Handle tool input delta
    pub fn handle_tool_input(&mut self, id: Option<&str>, delta: &str) {
        self.tool_diff.handle_tool_input(id, delta);
    }

    /// Get parsed input for this call (before handle_tool_exec clears it)
    pub fn get_tool_input(&self, id: &str) -> serde_json::Value {
        self.tool_diff.tool_input_json(id)
    }

    /// Handle tool exec - cache file content if edit/write
    pub fn handle_tool_exec(&mut self, id: &str, name: &str) {
        self.tool_diff.handle_tool_exec(id, name);
    }

    /// Handle tool done - generate diff if we have pending data
    pub fn handle_tool_done(&mut self, id: &str, name: &str, output: &str) -> String {
        self.tool_diff.finish_tool(id, name, output)
    }

    /// Clear pending diff state
    pub fn clear_pending(&mut self) {
        self.tool_diff.clear();
    }

    /// Per-API-call output token watermark (for TPS delta accumulation).
    pub fn call_output_tokens_seen(&mut self) -> &mut u64 {
        &mut self.call_output_tokens_seen
    }

    /// Reset per-call output token watermark.
    pub fn reset_call_output_tokens_seen(&mut self) {
        self.call_output_tokens_seen = 0;
    }
}
