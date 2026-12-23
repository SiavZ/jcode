// Purpose: Register the CLI command modules and hold the shared run report types.
// Invariants: Commands are reached through this module so their public paths stay stable.
// Outbound module/file tree:
// src/cli/commands.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/gateway.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/auth_test.rs
// ├── src/cli/commands/ambient.rs
// ├── src/cli/commands/browser.rs
// ├── src/cli/commands/build_store.rs
// ├── src/cli/commands/cloud_sessions.rs
// ├── src/cli/commands/cloud_sessions/config.rs
// ├── src/cli/commands/cloud_sessions/dashboard.rs
// ├── src/cli/commands/cloud_sessions/jade_helper.rs
// ├── src/cli/commands/cloud_sessions/sync.rs
// ├── src/cli/commands/live_session.rs
// ├── src/cli/commands/memory_commands.rs
// ├── src/cli/commands/menubar.rs
// ├── src/cli/commands/model_listing.rs
// ├── src/cli/commands/model_routes.rs
// ├── src/cli/commands/pair.rs
// ├── src/cli/commands/provider_setup.rs
// ├── src/cli/commands/report_info.rs
// ├── src/cli/commands/restart.rs
// ├── src/cli/commands/run_agent.rs
// ├── src/cli/commands/run_mcp_wait.rs
// ├── src/cli/commands/run_ndjson.rs
// ├── src/cli/commands/run_output.rs
// ├── src/cli/commands/run_prompt.rs
// ├── src/cli/commands/run_startup.rs
// ├── src/cli/commands/server_control.rs
// ├── src/cli/commands/todo_followup.rs
// ├── src/cli/commands/turn_envelope_tests.rs
// ├── src/cli/commands_json_output.rs
// ├── src/cli/commands_tests.rs
// └── src/cli/provider_init.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use anyhow::Result;
use serde::Serialize;
use std::io::Write;

use crate::{gateway, memory, session, storage};

mod ambient;
mod browser;
mod cloud_sessions;
mod live_session;
mod pair;
mod run_agent;
mod run_mcp_wait;
mod run_ndjson;
mod run_output;
mod run_startup;
mod server_control;

pub(crate) mod build_store;
mod menubar;
mod provider_setup;
mod report_info;
mod restart;
mod run_prompt;

pub(crate) use super::auth_test::run_post_login_validation;
#[cfg(test)]
pub(crate) use super::auth_test::{
    AuthTestChoicePlan, AuthTestTarget, ResolvedAuthTestTarget, auth_test_choice_plan,
    auth_test_error_is_retryable, configured_auth_test_targets, resolve_auth_test_targets,
};
pub use super::auth_test::{
    run_auth_test_command, run_auth_test_context_audit_command, run_auth_test_coverage_command,
};
pub use menubar::{ensure_menubar_helper_running, run_menubar_command};
pub(crate) use provider_setup::{ProviderAddOptions, run_provider_add_command};
pub use restart::{
    maybe_run_pending_restart_restore_on_startup, run_restart_clear_command,
    run_restart_restore_command, run_restart_save_command, run_restart_status_command,
};

pub use ambient::{AmbientSubcommand, run_ambient_command};
pub use browser::run_browser;
pub use cloud_sessions::{CloudSessionsSubcommand, CloudSubcommand, run_cloud_command};
pub use live_session::{
    CompanionFlags, run_companion_command, run_dictate_command, run_session_rename_command,
    run_transcript_command,
};
pub use pair::run_pair_command;
pub use run_prompt::RunPrompt;
pub use server_control::{
    run_server_promote_command, run_server_reload_command, run_server_stop_command,
};

use run_agent::{restore_agent_session_if_requested, run_single_message_with_agent};
use run_mcp_wait::{run_command_mcp_enabled, wait_for_cold_cache_mcp_tools};

// The test modules below reach these through `use super::*`.
#[cfg(test)]
use cloud_sessions::{
    config::{
        cloud_sessions_config_path, load_cloud_sessions_config, run_cloud_sessions_configure,
    },
    dashboard::{
        CloudSessionListItem, dashboard_views_dir, parse_cloud_session_list_json, relative_link,
        render_cloud_sessions_dashboard_html, sanitize_filename,
    },
    jade_helper::{
        build_jade_sessions_args, build_jade_sessions_args_with_config, cloud_sessions_helper_env,
        resolve_jade_sessions_helper,
    },
    sync::{
        CloudSessionsSyncRequest, CloudSessionsSyncState, cloud_sessions_sync_state_path,
        collect_sync_candidates, is_syncable_session_stem, load_cloud_sessions_sync_state,
        run_cloud_sessions_sync, save_cloud_sessions_sync_state,
    },
};
#[cfg(test)]
use run_agent::{explain_run_failover_prompt, forward_background_completions};
#[cfg(test)]
use run_output::{follow_up_output, run_report_provider_name};
#[cfg(test)]
use server_control::{
    ServerReloadReport, run_server_reload_command_to, validate_server_reload_report,
};

pub enum MemorySubcommand {
    List {
        scope: String,
        tag: Option<String>,
    },
    Search {
        query: String,
        semantic: bool,
    },
    Export {
        output: String,
        scope: String,
    },
    Import {
        input: String,
        scope: String,
        overwrite: bool,
    },
    Stats,
    ClearTest,
}

mod memory_commands;
pub use memory_commands::run_memory_command;
#[cfg(test)]
use memory_commands::run_memory_command_for_dir;

pub use gateway::{detect_tailscale_dns_name, parse_tailscale_dns_name, resolve_connect_host};

#[derive(Debug, Serialize)]
struct RunCommandReport {
    session_id: String,
    provider: String,
    model: String,
    text: String,
    usage: crate::agent::TokenUsage,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_poke_stopped: Option<serde_json::Value>,
    run_usage: Option<RunUsage>,
}

#[derive(Debug, Default)]
struct NdjsonRunState {
    text: String,
    attempt_start: usize,
    session_id: Option<String>,
    upstream_provider: Option<String>,
    connection_type: Option<String>,
    connection_phase: Option<String>,
    status_detail: Option<String>,
    requested_service_tier: Option<String>,
    served_service_tier: Option<String>,
}

impl NdjsonRunState {
    /// Compare wire metadata only. A match is not independent confirmation of
    /// backend routing or billing, especially on subscription-backed endpoints.
    fn service_tier_report_status(&self) -> &'static str {
        let Some(reported) = self.served_service_tier.as_deref() else {
            return "not_reported";
        };
        if reported == "auto" {
            return "unresolved";
        }
        fn canonical(tier: &str) -> &str {
            match tier {
                "off" | "standard" | "default" | "auto" => "default",
                "fast" | "priority" => "priority",
                _ => tier,
            }
        }
        if canonical(self.requested_service_tier.as_deref().unwrap_or("default"))
            == canonical(reported)
        {
            "reported_match"
        } else {
            "reported_mismatch"
        }
    }
}

pub fn run_auth_status_command(emit_json: bool) -> Result<()> {
    report_info::run_auth_status_command(emit_json)
}

pub async fn run_auth_doctor_command(
    provider_arg: Option<&str>,
    validate: bool,
    emit_json: bool,
) -> Result<()> {
    report_info::run_auth_doctor_command(provider_arg, validate, emit_json).await
}

pub fn run_provider_list_command(emit_json: bool) -> Result<()> {
    report_info::run_provider_list_command(emit_json)
}

pub async fn run_provider_current_command(
    choice: &super::provider_init::ProviderChoice,
    model: Option<&str>,
    emit_json: bool,
) -> Result<()> {
    report_info::run_provider_current_command(choice, model, emit_json).await
}

pub fn run_version_command(emit_json: bool) -> Result<()> {
    report_info::run_version_command(emit_json)
}

pub async fn run_usage_command(emit_json: bool) -> Result<()> {
    report_info::run_usage_command(emit_json).await
}

/// Run a standalone, in-process agent, including its local continuation loop.
///
/// Even when a daemon is available (or started on demand for swarm tools), it
/// does not own this agent or receive its turns. Daemon-owned auto-poke applies
/// only to daemon sessions, so these local loops must remain enabled here.
pub use run_startup::run_single_message_command;

mod todo_followup;
#[cfg(test)]
use todo_followup::{RunAutoPokeFollowUp, RunFollowUps};
#[cfg(test)]
use todo_followup::{
    build_run_auto_poke_follow_up_from_todos, prepare_run_todo_follow_up,
    run_actionable_poke_message, run_actionable_todos, run_blocked_notice,
    run_cannot_complete_notice, run_user_auth_notice, take_run_gate_digest,
    take_run_gate_digest_if_turn_ended,
};

/// Legacy CLI adapters consume the payload even when an identity-aware peer
/// sends an explicit envelope. Unwrap iteratively to tolerate nested envelopes.
pub(super) fn unwrap_turn_event(
    mut event: crate::protocol::ServerEvent,
) -> crate::protocol::ServerEvent {
    while let crate::protocol::ServerEvent::TurnEvent { event: inner, .. } = event {
        event = *inner;
    }
    event
}

#[path = "commands_json_output.rs"]
mod json_output;
use json_output::*;
#[path = "commands/model_listing.rs"]
mod model_listing;

#[cfg(test)]
mod turn_envelope_tests;
pub use model_listing::run_model_command;

mod model_routes;
use model_routes::*;

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
