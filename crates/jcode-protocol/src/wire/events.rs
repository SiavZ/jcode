// Purpose: Assemble ServerEvent and define account limits, recovery cursors and turn identities.
// Invariants: Keep the type discriminator, recursive turn event shape and backward-compatible optional account fields.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/account_usage_tests.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/events/session_events.rs
// ├── crates/jcode-protocol/src/wire/events/stream_events.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-protocol/src/wire/events.rs
// ├── ./crates/jcode-app-core/src/server/{available_models_cache.rs, available_models_dedup.rs, await_members_state.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_await.rs, comm_control.rs, comm_control_assigned.rs, comm_control_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_plan.rs, comm_plan_tests.rs, comm_report_durability_tests.rs, comm_session.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_stop.rs, comm_session_tests.rs, comm_spawn_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync.rs, comm_sync_summary_tests.rs, lane_dispatch.rs, swarm.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_cascade_tests.rs, swarm_completion_tests.rs, swarm_mutation_state.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_mutation_state_tests.rs, swarm_owner_tests.rs, swarm_persistence.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_publication_replacement_tests.rs, swarm_status.rs, swarm_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_turn_cancel.rs, swarm_watchdog.rs, worker_reaper.rs, worker_revive.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs}
// ├── ./crates/jcode-app-core/src/server/comm_await/{watcher.rs} ./crates/jcode-app-core/src/server/comm_control/{assign.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{dispatch.rs, handoff.rs, plan_changes.rs, task_control.rs, wake.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_blocked.rs, assign_busy_skip.rs, assign_double.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_less_loaded.rs, assign_next_dependency.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_next_metadata.rs, assign_ready_agent.rs, assign_task.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_any.rs, await_background_expired.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_cache_freshness.rs, await_dependencies.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_explicit_stop.rs, await_lagged.rs, await_late_joiners.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_reload_deadline.rs, await_reload_final.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_upgrade_background.rs, cancellation.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{client_attached_dispatch.rs, progress_publication.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{reassignment.rs, retry_and_wake.rs, task_control.rs}
// ├── ./crates/jcode-app-core/src/server/comm_plan/{proposal.rs}
// ├── ./crates/jcode-app-core/src/server/comm_plan_tests/{delivery.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{coordination.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{admission.rs}
// ├── ./crates/jcode-app-core/src/server/comm_sync/{plan.rs}
// ├── ./crates/jcode-app-core/src/server/comm_sync_summary_tests/{access.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{delivery.rs} ./crates/jcode-app-core/src/server/swarm/{departure.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{plans.rs, progress.rs, restart_notice.rs, status_broadcast.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_completion_tests/{publication.rs, quiet.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_owner_tests/{salvage.rs, status.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence/{recovery.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_tests/{broadcasts.rs, departure.rs, fanout.rs}
// ├── ./crates/jcode-base/src/usage/{accounts.rs, recovery.rs, remote_accounts.rs, snapshots.rs, startup_snapshot.rs}
// ├── ./crates/jcode-base/src/usage/startup_snapshot/{tests.rs} ./crates/jcode-protocol/src/{protocol_tests.rs, wire.rs}
// ├── ./crates/jcode-protocol/src/protocol_tests/{agent_control.rs, comm_requests.rs, comm_responses.rs, core_events.rs}
// ├── ./crates/jcode-protocol/src/protocol_tests/{history_events.rs, misc_events.rs, rewind_and_stream.rs}
// ├── ./crates/jcode-protocol/src/protocol_tests/{session_accounts.rs, subscription.rs, turn_identity.rs}
// ├── ./crates/jcode-protocol/src/wire/{account_usage_tests.rs} ./crates/jcode-tui/src/tui/app/{compaction_notice_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote.rs, remote_effort_tests.rs, remote_tests.rs, replay_export.rs, replay_live.rs}
// ├── ./crates/jcode-tui/src/tui/app/{retained_contract_tests.rs, rewind.rs, run_shell_remote_execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tasks_dialog_stop.rs, tui_state_sidebar_usage_tests.rs, tui_state_widget_usage_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_remote_recovery.rs, usage_reset_tests.rs, usage_reset_widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs, kv_cache_miss_tests.rs, latency.rs, server_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_events_event_dispatch.rs, ssh_sessions.rs, ssh_sessions_tests.rs, tick.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{turn_identity.rs, turn_identity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/effort/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests/{refresh_notices.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs, catalog.rs, collaboration.rs, control_replies.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{errors.rs, history.rs, injections.rs, model_changed.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{notifications.rs, progress.rs, runtime_command_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{session.rs, stream.rs, terminal.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/turn_identity_tests/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{client_reload_safety.rs, history.rs, submission.rs, swarm_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/{agent_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/replay/{events.rs} ./crates/jcode-tui/src/tui/app/tasks_dialog_stop/{replies.rs}
// ├── ./crates/jcode-tui/src/tui/app/tasks_dialog_stop/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{agent_profile_commands.rs, attachment_redirect.rs, cache_prompt_accounting.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{credentials_changed_resend.rs, idle_soft_interrupt_cancel.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_image_provenance.rs, live_api_cost.rs, serverless_local_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{usage_snapshot_corrections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/agent_profile_commands/{profile_picker.rs, profile_sources.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/attachment_redirect/{redirect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_yield.rs, provider_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/{account_switch_retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/{clear_ack.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/live_api_cost/{call_settlement.rs, receipt_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_anchors.rs, reasoning_integrity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/{attempt_retries.rs}
// ├── ./crates/jcode-tui/src/tui/app/usage_reset/{state.rs} ./crates/jcode-tui/src/tui/app/window_account/{local.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_chrome_tests.rs, preview_telemetry_tests.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/{release_screenshots.rs}
//! Events emitted by the daemon wire protocol.

use super::*;

/// Causal order within one daemon lifetime, independent of host clocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecoveryCursor {
    pub daemon: String,
    pub sequence: u64,
}

/// A live usage probe that confirmed headroom for one account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsageRecovery {
    pub provider: String,
    pub account_label: String,
    #[serde(default)]
    pub checked_at_unix_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<UsageRecoveryCursor>,
}

/// A provider-reported account limit beyond the two legacy quota slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsageWindow {
    pub label: String,
    pub usage_ratio: f32,
    pub resets_at: Option<String>,
}

/// Credential-free usage attributed to an OAuth account on the daemon host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsageSnapshot {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_windows: Vec<AccountUsageWindow>,
    pub label: String,
    pub email: Option<String>,
    pub exhausted: bool,
    pub primary_label: Option<String>,
    pub five_hour_ratio: Option<f32>,
    pub secondary_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour_resets_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seven_day_resets_at: Option<String>,
    pub seven_day_ratio: Option<f32>,
    pub resets_at: Option<String>,
    pub error: Option<String>,
    /// Banked usage resets claimable now. `None` when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banked_resets: Option<u64>,
    /// RFC3339 expiry of the soonest-expiring banked reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banked_expires_at: Option<String>,
    /// RFC3339 time the next banked reset unlocks when none are claimable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banked_next_at: Option<String>,
}

#[cfg(test)]
#[path = "account_usage_tests.rs"]
mod account_usage_tests;

/// Identity of a turn within one runtime incarnation. Request IDs are not turn IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnIdentity {
    pub runtime_generation: String,
    pub turn_id: u64,
}

#[macro_use]
mod stream_events;
#[macro_use]
mod session_events;
#[macro_use]
mod control_events;

// Rust macros must emit a whole enum. Each group appends its variants in wire order.
macro_rules! define_server_event {
    ($($variants:tt)*) => {
        /// Server event sent to client
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "type")]
        #[expect(
            clippy::large_enum_variant,
            reason = "wire protocol prioritizes straightforward serde payloads over boxing every larger event variant"
        )]
        pub enum ServerEvent {
            $($variants)*
        }
    };
}

stream_events! { session_events control_events define_server_event }
