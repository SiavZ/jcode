// Purpose: Compose the tool modules, expose registry state and derive dispatch names for MCP proxies.
// Invariants: Share the tool map and policy index across registry handles and compute MCP names from the complete proxy set.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/ambient.rs
// ├── crates/jcode-app-core/src/tool/applet.rs
// ├── crates/jcode-app-core/src/tool/apply_patch.rs
// ├── crates/jcode-app-core/src/tool/ask_user.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/batch.rs
// ├── crates/jcode-app-core/src/tool/bg.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/clock.rs
// ├── crates/jcode-app-core/src/tool/codemode.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/computer/mod.rs
// ├── crates/jcode-app-core/src/tool/config_edit_notice.rs
// ├── crates/jcode-app-core/src/tool/conversation_search.rs
// ├── crates/jcode-app-core/src/tool/debug_socket.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/tool/edit.rs
// ├── crates/jcode-app-core/src/tool/edit_stats.rs
// ├── crates/jcode-app-core/src/tool/env.rs
// ├── crates/jcode-app-core/src/tool/feedback.rs
// ├── crates/jcode-app-core/src/tool/file_diff.rs
// ├── crates/jcode-app-core/src/tool/file_lock.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/goal.rs
// ├── crates/jcode-app-core/src/tool/inflight.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-app-core/src/tool/jcode_docs.rs
// ├── crates/jcode-app-core/src/tool/large_output.rs
// ├── crates/jcode-app-core/src/tool/load_tools.rs
// ├── crates/jcode-app-core/src/tool/lsp.rs
// ├── crates/jcode-app-core/src/tool/manual_subagent.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/memory.rs
// ├── crates/jcode-app-core/src/tool/name_policy.rs
// ├── crates/jcode-app-core/src/tool/name_suggestions.rs
// ├── crates/jcode-app-core/src/tool/panel.rs
// ├── crates/jcode-app-core/src/tool/patch.rs
// ├── crates/jcode-app-core/src/tool/plugin_mcp_refresh.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/read.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/registry_lifecycle.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_allow_list_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_surface.rs
// ├── crates/jcode-app-core/src/tool/registry_output.rs
// ├── crates/jcode-app-core/src/tool/registry_touched_paths.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/serde_coerce.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-app-core/src/tool/side_panel.rs
// ├── crates/jcode-app-core/src/tool/skill.rs
// ├── crates/jcode-app-core/src/tool/skill_generation.rs
// ├── crates/jcode-app-core/src/tool/tests.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/user_response.rs
// ├── crates/jcode-app-core/src/tool/webfetch.rs
// ├── crates/jcode-app-core/src/tool/websearch.rs
// ├── crates/jcode-app-core/src/tool/withheld_identity.rs
// ├── crates/jcode-app-core/src/tool/write.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/mod.rs
// ├── ./crates/jcode-app-core/src/agent/{construction.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{malformed_tool_call_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{session_options.rs, tool_access.rs, tool_definitions.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{tool_round.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/deferred_tools/{announcements.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{mcp_exposure.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_cycle.rs, runner_delivery.rs, runner_durable_tests.rs}
// ├── ./crates/jcode-app-core/src/{lib.rs, serverless_runtime.rs} ./crates/jcode-app-core/src/server/{client_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs} ./crates/jcode-app-core/src/server/debug/{clients.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{settings.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/tool/{agentgrep.rs, agentgrep_tests.rs, ambient.rs, applet.rs, applet_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{apply_patch.rs, apply_patch_tests.rs, batch.rs, batch_tests.rs, client_approval.rs}
// ├── ./crates/jcode-app-core/src/tool/{client_approval_tests.rs, clock.rs, codemode.rs, codemode_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{config_edit_notice_tests.rs, debug_socket.rs, edit.rs, edit_stats.rs, env.rs}
// ├── ./crates/jcode-app-core/src/tool/{feedback.rs, file_diff.rs, jcode_docs.rs, load_tools.rs, lsp.rs}
// ├── ./crates/jcode-app-core/src/tool/{lsp_special_file_tests.rs, name_suggestions.rs, panel.rs, panel_tests.rs, patch.rs}
// ├── ./crates/jcode-app-core/src/tool/{patch_tests.rs, read.rs, registry_builtins.rs, registry_catalog.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_dispatch.rs, registry_handles.rs, registry_mcp_surface.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_output.rs, sdk.rs, side_panel.rs, side_panel_tests.rs, skill.rs}
// ├── ./crates/jcode-app-core/src/tool/{skill_generation.rs, skill_tests.rs, tests_part_01.rs, tests_part_02.rs}
// ├── ./crates/jcode-app-core/src/tool/{tests_part_03.rs, tests_part_04.rs, tests_part_05.rs, write.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{channel.rs, permission.rs, schedule.rs, schedule_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{session_registry.rs} ./crates/jcode-app-core/src/tool/bash/{execution.rs}
// ├── ./crates/jcode-app-core/src/tool/bash/{foreground.rs} ./crates/jcode-app-core/src/tool/bash_tests/{foreground.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{handoff.rs} ./crates/jcode-app-core/src/tool/bg/{actions.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/bg/{wait.rs} ./crates/jcode-app-core/src/tool/communicate/{output.rs, status.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/mcp/{discovery.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{approval_tests.rs, effect_tests.rs, execution_guard.rs, guard_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{management.rs, management_tests.rs, mod.rs, session.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/read/{tests.rs} ./crates/jcode-app-core/src/tool/remote_exec/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/tests/{builds.rs} ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision_stdio.rs, sdk.rs} ./crates/jcode-tui/src/tui/{app.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, kv_cache_provider_identity.rs, model_effort_step.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_quality_first_fixture.rs, state_model_poke_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{catalog_cache.rs, catalog_failures.rs, cerebras_login.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_activation.rs, provider_labels.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{provider_fixtures.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_02/{credential_fallback.rs, picker_providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_initial_state.rs, tui_lifecycle_remote_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime.rs, tui_lifecycle_startup.rs, turn_fields.rs}
// └── ./src/cli/commands/tests/{session_routing.rs}
pub(crate) const BACKGROUND_WAIT_GUIDANCE: &str = "Meanwhile, work on anything that does not depend on its result. Do not start a second copy or change inputs it is still using.";
/// What a backgrounded task's reply tells the model about its completion.
pub(crate) fn background_delivery_notice(wake: bool) -> &'static str {
    if wake {
        "You will be notified when it completes — do not poll or sleep while waiting."
    } else {
        "You will not be notified when it completes; check on it with `bg` when you need its result."
    }
}

mod agentgrep;
pub mod ambient;
mod apply_patch;
mod ask_user;
mod bash;
mod batch;
mod bg;
#[cfg(unix)]
pub(crate) mod bridge_reload;
mod browser;
mod calendar;
pub mod client_approval;
mod codemode;
pub(crate) mod communicate;
pub(crate) use communicate::CommunicateTool;
#[cfg(target_os = "macos")]
mod computer;
mod config_edit_notice;
mod conversation_search;
mod debug_socket;
mod desktop_selfdev;
mod edit;
mod edit_stats;
pub mod feedback;
mod file_diff;
pub(crate) mod file_lock;
mod gmail;
// The initiative tool is intentionally unregistered (4928a1c92) but kept for re-enable.
pub mod applet;
pub(crate) mod clock;
#[allow(dead_code)]
mod goal;
pub mod inflight;
mod jcode_docs;
mod plugin_mcp_refresh;
mod registry_builtins;
mod registry_catalog;
mod registry_dispatch;
mod registry_handles;
mod registry_lifecycle;
mod registry_mcp;
mod registry_mcp_session;
mod registry_mcp_surface;
mod registry_output;
mod registry_touched_paths;
use plugin_mcp_refresh::PluginMcpRefresh;
pub use registry_handles::Registry;
pub(crate) use registry_handles::WeakRegistry;
pub(crate) mod load_tools;
mod lsp;
pub use jcode_docs::{BundledDocs, bundled_docs, register_bundled_docs};
mod manual_subagent;
pub mod mcp;
pub use manual_subagent::manual_subagent_input;
pub mod env;
pub(crate) mod inline_html;
mod memory;
mod name_suggestions;
mod panel;
mod patch;
mod read;
pub mod remote_exec;
pub(crate) mod sdk;
pub mod selfdev;
pub(crate) mod serde_coerce;
pub(crate) mod session_http;
mod session_search;
pub(crate) mod session_search_index;
mod side_panel;
mod skill;
pub(crate) mod skill_generation;
mod todo;
mod user_response;
mod webfetch;
mod websearch;
mod withheld_identity;
mod write;

use withheld_identity::withheld_call_key;

use crate::compaction::CompactionManager;
use crate::provider::Provider;
use crate::skill::SkillRegistry;
use anyhow::Result;
use jcode_message_types::ToolDefinition;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

mod name_policy;
pub mod policy;
pub(crate) use name_policy::{tool_name_is_allowed, tool_name_is_disabled};
pub(crate) use registry_catalog::session_mcp_alias_is_allowed;
#[cfg(test)]
pub(crate) use registry_catalog::session_mcp_dispatch_is_allowed;
use registry_catalog::{McpPolicyIndex, ensure_mcp_action_allowed};
use std::sync::{LazyLock, RwLock as StdRwLock};
use tokio::sync::RwLock;

pub(crate) use ask_user::route as ask_user_route;
pub(crate) use jcode_tool_core::intent_schema_property;
pub use jcode_tool_core::{
    AskUserInputRequest, ClientInputRequest, StdinInputRequest, Tool, ToolApprovalInputRequest,
    ToolContext, ToolExecutionMode,
};
pub use jcode_tool_types::{ToolImage, ToolOutput};
pub(crate) use session_search::spawn_recent_index_warmup;

use policy::session_tool_policy;
pub(crate) use policy::{
    PolicyGrant, SessionToolPolicyRegistration, creation_allows, install_creation_ceiling,
    register_session_tool_policy, register_session_tool_policy_with_grant, restrict_swarm_child,
};
#[cfg(test)]
pub(crate) use policy::{
    clear_session_tool_policy, session_tool_policy_allows_tool_for_test, set_session_tool_policy,
};

mod large_output;
use large_output::{
    OUTPUT_WITHHELD_MARKER, accepts_large_output, remember_withheld_call,
    take_repeated_withheld_call,
};

fn mcp_dispatch_names(proxies: &[Arc<dyn Tool>]) -> Vec<String> {
    let defs: Vec<_> = proxies
        .iter()
        .map(|tool| {
            let (server, raw) = tool.mcp_identity().expect("MCP proxy");
            (
                server.to_string(),
                crate::mcp::McpToolDef {
                    annotations: None,
                    name: raw.to_string(),
                    description: None,
                    input_schema: Value::Null,
                },
            )
        })
        .collect();
    crate::mcp::dispatch_names(&defs)
}

#[cfg(test)]
#[path = "registry_mcp_allow_list_tests.rs"]
mod mcp_allow_list_tests;

#[cfg(test)]
mod tests;
