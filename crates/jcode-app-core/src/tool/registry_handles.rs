// Purpose: Share registry resources across clones and provide non-owning handles for registry-backed tools.
// Invariants: Allocate independent compaction state on clone and require a live tool map for weak upgrades.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/skill.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/batch.rs
// ├── crates/jcode-app-core/src/tool/batch_tests.rs
// ├── crates/jcode-app-core/src/tool/codemode.rs
// ├── crates/jcode-app-core/src/tool/codemode_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_surface.rs
// ├── crates/jcode-app-core/src/tool/skill_generation_tests.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// ├── crates/jcode-app-core/src/tool/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
use super::*;

/// Registry of available tools (Arc-wrapped for sharing)
///
/// Clone creates a fresh CompactionManager so each subagent gets independent
/// message history tracking. Tools and skills are shared via Arc.
pub struct Registry {
    pub(super) tools: Arc<RwLock<HashMap<String, Arc<dyn Tool>>>>,
    pub(super) mcp_policy: Arc<StdRwLock<McpPolicyIndex>>,
    pub(super) plugin_mcp_refresh: Arc<RwLock<Option<PluginMcpRefresh>>>,
    pub(super) skills: Arc<RwLock<SkillRegistry>>,
    pub(super) compaction: Arc<RwLock<CompactionManager>>,
}

/// Non-owning handle used by tools stored inside a registry.
///
/// A tool cannot strongly own the registry containing it without creating an
/// Arc cycle. Upgrade this handle only for the duration of a tool call.
#[derive(Clone)]
pub(crate) struct WeakRegistry {
    tools: std::sync::Weak<RwLock<HashMap<String, Arc<dyn Tool>>>>,
    mcp_policy: Arc<StdRwLock<McpPolicyIndex>>,
    // Weak: the MCP manager it retains holds a WeakRegistry in its lazy-connect observer.
    plugin_mcp_refresh: std::sync::Weak<RwLock<Option<PluginMcpRefresh>>>,
    skills: Arc<RwLock<SkillRegistry>>,
    compaction: Arc<RwLock<CompactionManager>>,
}

impl WeakRegistry {
    pub(crate) fn upgrade(&self) -> Option<Registry> {
        Some(Registry {
            tools: self.tools.upgrade()?,
            mcp_policy: Arc::clone(&self.mcp_policy),
            plugin_mcp_refresh: self.plugin_mcp_refresh.upgrade()?,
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

impl Registry {
    pub(crate) fn downgrade(&self) -> WeakRegistry {
        WeakRegistry {
            tools: Arc::downgrade(&self.tools),
            mcp_policy: Arc::clone(&self.mcp_policy),
            plugin_mcp_refresh: Arc::downgrade(&self.plugin_mcp_refresh),
            skills: Arc::clone(&self.skills),
            compaction: Arc::clone(&self.compaction),
        }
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
