// Purpose: Expose turn ownership, usage and session identity and update the working directory for pending context.
// Invariants: Validate mutations against the active turn lease and preserve the original working directory once user history exists.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/tool_unlock.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/idle_hibernation.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/provider_metadata_tests.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests/cache_session_affinity.rs
// ├── crates/jcode-app-core/src/agent_tests/checkpoint_input.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency.rs
// ├── crates/jcode-app-core/src/agent_tests/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_remote_cache.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/usage_history.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent_tests/sdk_prompt_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/agent_tests/soft_interrupt_images.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming/usage.rs
// ├── crates/jcode-app-core/src/agent_tests_additional_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/progress_publication.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
use super::*;

impl Agent {
    pub(crate) fn restored_default_model(&self) -> Option<&str> {
        self.restored_default_model.as_deref()
    }

    pub fn user_choice_revision(&self) -> u64 {
        self.turn_ownership.observer().user_choice_revision()
    }

    pub(crate) fn server_turn_observer(&self) -> TurnObserver {
        self.turn_ownership.observer()
    }

    pub(crate) fn claim_runtime_mutation(&self) -> Result<RuntimeMutationLease> {
        self.turn_ownership.claim_mutation()
    }

    pub(crate) fn claim_server_turn(&self) -> Result<TurnLease> {
        let lease = self.turn_ownership.claim()?;
        crate::tool::client_approval::turn_starts(self.session_id());
        Ok(lease)
    }

    /// A signal that resolves once the current server turn releases its lease.
    /// Grab it under the agent lock, then await it without the lock held, so a
    /// just-cancelled resume can drop its lease before a replacement claims.
    pub(crate) fn turn_release_signal(&self) -> TurnReleaseSignal {
        self.turn_ownership.release_signal()
    }

    pub(crate) fn validate_server_turn(&self, lease: &TurnLease) -> Result<()> {
        self.turn_ownership.validate(lease)
    }

    /// The last streamed turn was a deliberate empty reply (`no_reply`).
    pub fn last_turn_no_reply(&self) -> bool {
        self.last_turn_no_reply
    }

    /// A turn dropped before it ran (a stale provider wake) did no work.
    pub fn end_turn_without_reply(&mut self) {
        self.last_turn_no_reply = true;
    }

    pub fn session_id(&self) -> &str {
        &self.session.id
    }

    /// Desktop self-development is selected by the session checkout, including
    /// restored sessions. It must not set the CLI canary/reload flags.
    pub fn is_desktop_selfdev(&self) -> bool {
        self.session
            .working_dir
            .as_deref()
            .map(std::path::Path::new)
            .and_then(jcode_selfdev_types::desktop_repo_root)
            .is_some()
    }

    pub(crate) fn set_working_dir_for_pending_context(&mut self, working_dir: Option<String>) {
        if working_dir.is_some() {
            if self.session.original_working_dir.is_none()
                && self.session.working_dir != working_dir
                && self
                    .session
                    .messages
                    .iter()
                    .any(|message| message.role == Role::User)
            {
                self.session.original_working_dir = self.session.working_dir.clone();
            }
            self.session.working_dir = working_dir;
            self.unlock_tools();
            self.session.refresh_initial_session_context_message();
        }
    }

    /// Get the last token usage from the most recent API request
    pub fn last_usage(&self) -> &TokenUsage {
        &self.last_usage
    }

    pub fn token_usage_totals(&self) -> crate::protocol::TokenUsageTotals {
        self.session.token_usage_totals()
    }
}
