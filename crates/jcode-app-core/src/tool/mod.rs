// Purpose: Own shared registry state and publish MCP catalog changes for active server registrations.
// Invariants: Registry clones share tools and skills but start with independent compaction state. MCP replacements update aliases while holding the tool map writer.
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
// ├── crates/jcode-app-core/src/tool/registry_lifecycle.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_allow_list_tests.rs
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
// └── crates/jcode-app-core/src/tool/write.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/ambient/runner_cycle.rs
// ├── crates/jcode-app-core/src/ambient/runner_delivery.rs
// ├── crates/jcode-app-core/src/ambient/runner_durable_tests.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/tool/ambient.rs
// ├── crates/jcode-app-core/src/tool/ambient/channel.rs
// ├── crates/jcode-app-core/src/tool/ambient/permission.rs
// ├── crates/jcode-app-core/src/tool/ambient/schedule.rs
// ├── crates/jcode-app-core/src/tool/ambient/session_registry.rs
// ├── crates/jcode-app-core/src/tool/feedback.rs
// ├── crates/jcode-app-core/src/tool/policy/approval_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/effect_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
// ├── crates/jcode-app-core/src/tool/policy/guard_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/management.rs
// ├── crates/jcode-app-core/src/tool/policy/management_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/policy/tests.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_output.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/kv_cache_provider_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// └── src/cli/commands/tests/session_routing.rs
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
mod registry_mcp;
mod registry_output;
use plugin_mcp_refresh::PluginMcpRefresh;
pub(crate) mod load_tools;
mod lsp;
pub use jcode_docs::{BundledDocs, bundled_docs, register_bundled_docs};
mod manual_subagent;
pub mod mcp;
pub use manual_subagent::manual_subagent_input;
pub mod env;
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

#[path = "name_policy.rs"]
mod name_policy;
pub mod policy;
pub(crate) use name_policy::tool_name_is_allowed;
#[cfg(test)]
pub(crate) use registry_catalog::session_mcp_dispatch_is_allowed;
use registry_catalog::{
    McpPolicyIndex, ensure_mcp_action_allowed, is_fixed_mcp_tool, is_mcp_tool_name,
};
pub(crate) use registry_catalog::{session_mcp_alias_is_allowed, tool_name_is_disabled};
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

/// Registry of available tools (Arc-wrapped for sharing)
///
/// Clone creates a fresh CompactionManager so each subagent gets independent
/// message history tracking. Tools and skills are shared via Arc.
pub struct Registry {
    tools: Arc<RwLock<HashMap<String, Arc<dyn Tool>>>>,
    mcp_policy: Arc<StdRwLock<McpPolicyIndex>>,
    plugin_mcp_refresh: Arc<RwLock<Option<PluginMcpRefresh>>>,
    skills: Arc<RwLock<SkillRegistry>>,
    compaction: Arc<RwLock<CompactionManager>>,
}

/// Non-owning handle used by tools stored inside a registry.
///
/// A tool cannot strongly own the registry containing it without creating an
/// Arc cycle. Upgrade this handle only for the duration of a tool call.
#[derive(Clone)]
pub(crate) struct WeakRegistry {
    tools: std::sync::Weak<RwLock<HashMap<String, Arc<dyn Tool>>>>,
    mcp_policy: Arc<StdRwLock<McpPolicyIndex>>,
    plugin_mcp_refresh: Arc<RwLock<Option<PluginMcpRefresh>>>,
    skills: Arc<RwLock<SkillRegistry>>,
    compaction: Arc<RwLock<CompactionManager>>,
}

impl WeakRegistry {
    pub(crate) fn upgrade(&self) -> Option<Registry> {
        Some(Registry {
            tools: self.tools.upgrade()?,
            mcp_policy: Arc::clone(&self.mcp_policy),
            plugin_mcp_refresh: Arc::clone(&self.plugin_mcp_refresh),
            skills: Arc::clone(&self.skills),
            compaction: Arc::clone(&self.compaction),
        })
    }
}

impl Clone for Registry {
    fn clone(&self) -> Self {
        Self {
            tools: self.tools.clone(),
            mcp_policy: Arc::clone(&self.mcp_policy),
            plugin_mcp_refresh: Arc::clone(&self.plugin_mcp_refresh),
            skills: self.skills.clone(),
            // Each clone gets a fresh CompactionManager to prevent parallel
            // subagents from corrupting each other's message history
            compaction: Arc::new(RwLock::new(CompactionManager::new())),
        }
    }
}

#[path = "registry_touched_paths.rs"]
mod registry_touched_paths;

#[path = "registry_lifecycle.rs"]
mod registry_lifecycle;

impl Registry {
    pub(crate) fn downgrade(&self) -> WeakRegistry {
        WeakRegistry {
            tools: Arc::downgrade(&self.tools),
            mcp_policy: Arc::clone(&self.mcp_policy),
            plugin_mcp_refresh: Arc::clone(&self.plugin_mcp_refresh),
            skills: Arc::clone(&self.skills),
            compaction: Arc::clone(&self.compaction),
        }
    }

    /// True when every fresh MCP tool already exists with an identical
    /// description and input schema, so replacing it would change nothing.
    fn mcp_tools_match(
        current: &HashMap<String, Arc<dyn Tool>>,
        fresh: &[(String, Arc<dyn Tool>)],
    ) -> bool {
        let by_identity: HashMap<(&str, &str), &Arc<dyn Tool>> = current
            .values()
            .filter_map(|tool| tool.mcp_identity().map(|id| (id, tool)))
            .collect();
        fresh.iter().all(|(_, tool)| {
            tool.mcp_identity()
                .and_then(|id| by_identity.get(&id))
                .is_some_and(|existing| {
                    existing.description() == tool.description()
                        && existing.parameters_schema() == tool.parameters_schema()
                })
        })
    }

    /// Refresh connected servers, retaining cached proxies for offline servers.
    /// Recompute aliases over the combined surface, not only the live subset.
    pub async fn refresh_mcp_tools(
        &self,
        fresh: Vec<(String, Arc<dyn Tool>)>,
        refreshed_servers: &[String],
    ) {
        self.refresh_mcp_tools_inner(fresh, refreshed_servers, false, None)
            .await;
    }

    /// Like [`Self::refresh_mcp_tools`], for a single newly connected server.
    /// The cached proxies advertised at spawn usually match the live catalog
    /// exactly, and rebuilding every alias across ~400 tools for each of ~13
    /// connections per session was most of a reload storm's CPU. When the
    /// server's tools are already registered with identical identities and
    /// definitions, nothing about the combined surface (and so no alias) can
    /// change, so skip the rebuild. Removals still go through the full path.
    pub async fn refresh_connected_mcp_server(
        &self,
        fresh: Vec<(String, Arc<dyn Tool>)>,
        server: &str,
    ) {
        self.refresh_mcp_tools_inner(fresh, std::slice::from_ref(&server.to_string()), true, None)
            .await;
    }

    async fn refresh_mcp_tools_inner(
        &self,
        fresh: Vec<(String, Arc<dyn Tool>)>,
        refreshed_servers: &[String],
        skip_if_unchanged: bool,
        registration: Option<&Arc<dyn Tool>>,
    ) -> bool {
        let mut tools = self.tools.write().await;
        if registration.is_some_and(|expected| {
            tools
                .get("mcp")
                .is_none_or(|current| !Arc::ptr_eq(current, expected))
        }) {
            return false;
        }
        if skip_if_unchanged {
            let mut existing: Vec<(&str, &str)> = tools
                .values()
                .filter_map(|tool| tool.mcp_identity())
                .filter(|(server, _)| refreshed_servers.iter().any(|s| s == server))
                .collect();
            let mut incoming: Vec<(&str, &str)> = fresh
                .iter()
                .filter_map(|(_, tool)| tool.mcp_identity())
                .collect();
            existing.sort_unstable();
            incoming.sort_unstable();
            if existing == incoming && Self::mcp_tools_match(&tools, &fresh) {
                return true;
            }
        }
        let mut proxies: Vec<Arc<dyn Tool>> = tools
            .values()
            .filter(|tool| {
                tool.mcp_identity()
                    .is_some_and(|(server, _)| !refreshed_servers.iter().any(|s| s == server))
            })
            .cloned()
            .collect();
        proxies.extend(fresh.into_iter().map(|(_, tool)| tool));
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
        let names = crate::mcp::dispatch_names(&defs);
        tools.retain(|_, tool| tool.mcp_identity().is_none());
        tools.extend(names.into_iter().zip(proxies));
        self.record_mcp_surface(&tools);
        true
    }

    /// Atomically replace the MCP surface. Aliases depend on the complete set,
    /// so inserting only new keys leaves obsolete cached aliases callable.
    pub async fn reconcile_mcp_tools(&self, fresh: Vec<(String, Arc<dyn Tool>)>) {
        let mut tools = self.tools.write().await;
        tools.retain(|_, tool| tool.mcp_identity().is_none());
        tools.extend(fresh);
        self.record_mcp_surface(&tools);
    }

    /// Remove exact server membership, never a lossy normalized prefix.
    pub async fn unregister_mcp_server(&self, server: &str) -> Vec<String> {
        let mut tools = self.tools.write().await;
        let mut removed = Vec::new();
        tools.retain(|name, tool| {
            let keep = !tool
                .mcp_identity()
                .is_some_and(|(owner, _)| owner == server);
            if !keep {
                removed.push(name.clone());
            }
            keep
        });
        self.record_mcp_surface(&tools);
        removed
    }

    /// Register MCP tools (MCP management and server tools)
    /// Connections happen in background to avoid blocking startup.
    /// If `event_tx` is provided, sends an McpStatus event when connections complete.
    /// If `shared_pool` is provided, shared servers reuse processes from the pool.
    pub async fn register_mcp_tools(
        &self,
        event_tx: Option<tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>>,
        shared_pool: Option<std::sync::Arc<crate::mcp::SharedMcpPool>>,
        session_id: Option<String>,
    ) {
        self.register_mcp_tools_for_dir(event_tx, shared_pool, session_id, None)
            .await
    }

    /// Point this registry's MCP servers at the session `/clear` made. The
    /// servers keep running, and their channel pushes (claude-peers, amq) must
    /// reach the new session: the one it replaced is retired and never reads.
    pub async fn rebind_mcp_session(&self, session_id: &str) {
        let manager = self
            .plugin_mcp_refresh
            .read()
            .await
            .as_ref()
            .map(|state| std::sync::Arc::clone(&state.manager));
        if let Some(manager) = manager {
            manager.read().await.rebind_session(session_id).await;
        }
    }

    /// Give a test registry an MCP manager without loading the user's config,
    /// which would start their real servers.
    #[cfg(test)]
    pub(crate) async fn install_mcp_manager_for_test(
        &self,
        manager: std::sync::Arc<RwLock<crate::mcp::McpManager>>,
    ) {
        *self.plugin_mcp_refresh.write().await = Some(PluginMcpRefresh::new(manager));
    }

    /// Get shared access to the skill registry
    pub fn skills(&self) -> Arc<RwLock<SkillRegistry>> {
        self.skills.clone()
    }

    /// Get shared access to the compaction manager
    pub fn compaction(&self) -> Arc<RwLock<CompactionManager>> {
        self.compaction.clone()
    }
}

#[cfg(test)]
#[path = "registry_mcp_allow_list_tests.rs"]
mod mcp_allow_list_tests;

#[cfg(test)]
mod tests;
