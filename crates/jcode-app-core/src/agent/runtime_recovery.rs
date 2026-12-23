// Purpose: Repair missing tool outputs and request compaction in the existing server session.
// Invariants: Keep the transcript and session identity while resetting stale provider and cache state.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/runtime_recovery.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/session_commands/mod.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
//! In-place runtime recovery shared by server-owned remote commands.
use super::*;

impl Agent {
    /// Recover the live server context without clearing history, changing the
    /// session ID, or moving work into a new laptop-owned session.
    pub(crate) fn recover_runtime_context(
        &mut self,
        trusted: &crate::session_commands::MetadataAuthorityContext<'_>,
    ) -> Result<serde_json::Value> {
        // Re-scan the whole transcript, including old interrupted tool calls.
        self.reset_tool_output_tracking();
        let repaired = self.repair_missing_tool_outputs();
        let had_provider_session =
            self.provider_session_id.is_some() || self.session.provider_session_id.is_some();
        self.reset_provider_session();
        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.locked_tools = None;
        let (compaction_message, compaction_started) =
            self.request_manual_compaction(None, trusted);
        self.persist_session_now()?;
        Ok(serde_json::json!({
            "session_id": self.session.id,
            "repaired_tool_outputs": repaired,
            "provider_session_reset": had_provider_session,
            "compaction_started": compaction_started,
            "compaction_message": compaction_message,
            "history_preserved": true,
        }))
    }
}
