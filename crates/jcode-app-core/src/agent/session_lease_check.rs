// Purpose: Check model selection, account binding and migration leases before running a turn.
// Invariants: Reject stale copies and unresolved relay routes before sending a provider request.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/agent/serverless_route_safety_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// └── crates/jcode-app-core/src/server/group_transfer/commands.rs
use super::*;

impl Agent {
    /// Refuse to run a model turn when this session moved to another machine
    /// or this in-memory copy is older than the transcript on disk.
    pub(crate) fn ensure_session_lease(&self) -> Result<()> {
        if self.provider.name() == "serverless" {
            let gateway_model = self.provider_model();
            let model_supported = self
                .session
                .model
                .as_deref()
                .is_none_or(|model| model == gateway_model);
            anyhow::ensure!(
                model_supported,
                "Serverless gateway could not restore this session's saved model. The saved model and account pins were kept unchanged. Select the model again with /model before retrying. No inference request was sent."
            );
        }
        if self.provider.name() != "serverless-byok" {
            crate::session_accounts::ensure_bound_account_route(
                self.provider.as_ref(),
                &self.session,
            )?;
        }
        // If the requested model was rejected, even the correct account
        // might be on a different model or billing method.
        anyhow::ensure!(
            !self.unresolved_relay_route(),
            "Could not restore this serverless session's saved route locally. Select a local model with /model before sending a request."
        );
        match self.session.migration_lease_block() {
            Some(block) => Err(anyhow::anyhow!("Session is not runnable here: {block}")),
            None => Ok(()),
        }
    }

    /// True when this copy may not run turns on this machine.
    pub(crate) fn session_lease_blocked(&self) -> bool {
        self.session.migration_lease_block().is_some()
    }

    /// True when a newer migrated transcript replaced this copy on disk.
    pub(crate) fn session_copy_is_stale(&self) -> bool {
        matches!(
            self.session.migration_lease_block(),
            Some(crate::storage::SessionLeaseBlock::StaleCopy { .. })
        )
    }
}
