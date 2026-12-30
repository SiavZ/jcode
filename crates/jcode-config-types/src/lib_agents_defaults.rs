// Purpose: Configure swarm spawning, model selection, memory retrieval and root reasoning effort.
// Invariants: Require opt-in and an exact allowlist match for agent-selected models. Resolve unknown or recursive root effort to low.
// Outbound module/file tree:
// crates/jcode-config-types/src/lib_agents_defaults.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_effort_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/tool/communicate/dispatch.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// └── crates/jcode-tui/src/tui/app/tui_state_inline_swarm_tests.rs
use serde::{Deserialize, Serialize};

/// Agent-specific model defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentsConfig {
    /// Leave unset (or use `"inherit"` / `"coordinator"`) to have spawned swarm
    /// agents inherit the spawning coordinator's model. Set to a concrete model
    /// string to change the worker default.
    pub swarm_model: Option<String>,
    /// Keep operator defaults instead of definition model, effort and tools.
    pub force_swarm_defaults: bool,
    /// Opt in to agent-selected worker models, restricted to the exact allowlist.
    pub swarm_model_selection: bool,
    /// Exact model/route strings the agent may request. Empty denies all overrides.
    pub swarm_model_allowlist: Vec<String>,
    /// Reasoning effort for spawned swarm workers (`"low"`, `"medium"`,
    /// `"high"`, ...). The swarm tool does not let agents choose worker
    /// effort. Unset inherits the parent default or level. Only independent launches fall back to `"low"`.
    pub swarm_effort: Option<String>,
    /// Root reasoning effort in swarm mode. Unset or invalid means `low`.
    /// This does not change worker effort (`swarm_effort`).
    pub swarm_root_effort: Option<String>,
    /// Default terminal mode for swarm-created agents.
    pub swarm_spawn_mode: SwarmSpawnMode,
    /// Jev Decisions provider for recall: auto, openrouter, typesafe, laya,
    /// aimlapi, or jcode. Auto uses a provider-specific BYOK credential before Jcode.
    #[serde(default = "default_memory_jev_provider")]
    pub memory_jev_provider: String,
    /// Optional model override for memory Jev Decisions.
    pub memory_jev_model: Option<String>,
    /// Optional model override for browser Jev Decisions.
    pub browser_jev_model: Option<String>,
    /// Optional model override for voice Jev Decisions.
    pub voice_jev_model: Option<String>,
    /// Minimum Jev relevance probability. Invalid values fail closed.
    #[serde(default = "default_memory_jev_threshold")]
    pub memory_jev_threshold: f32,
    /// Optional model override for memory extraction only, never recall.
    pub memory_model: Option<String>,
    /// Whether optional automatic memory extraction may use a text-generating
    /// sidecar. Recall always uses Jev and is independent of this setting.
    #[serde(default = "default_memory_sidecar_enabled")]
    pub memory_sidecar_enabled: bool,
    /// Legacy setting, retained for config compatibility. Jev recall ignores it.
    #[serde(default = "default_memory_rerank_cadence")]
    pub memory_rerank_cadence: usize,
    /// Legacy setting, retained for config compatibility. Jev recall ignores it.
    #[serde(default = "default_memory_rerank_votes")]
    pub memory_rerank_votes: usize,
    /// Legacy setting, retained for config compatibility. Jev recall ignores it.
    #[serde(default = "default_memory_rerank_min_agree")]
    pub memory_rerank_min_agree: usize,
    /// Legacy benchmark/debug embedding backend. Jev recall never uses it.
    #[serde(default = "default_memory_embedding_backend")]
    pub memory_embedding_backend: String,
    /// OpenAI embedding model name when `memory_embedding_backend = "openai"`.
    /// Unset = `text-embedding-3-small`. Env: `JCODE_MEMORY_EMBEDDING_MODEL`.
    #[serde(default)]
    pub memory_embedding_model: Option<String>,
    /// Optional override for the embeddings API base URL (no trailing slash),
    /// for OpenAI-compatible gateways. Unset = `https://api.openai.com/v1`.
    /// Env: `JCODE_MEMORY_EMBEDDING_BASE_URL`.
    #[serde(default)]
    pub memory_embedding_base_url: Option<String>,
    /// Optional override for the remote embedding dimensionality (vector-space
    /// metadata / sanity checks). Unset = inferred from the model name.
    #[serde(default)]
    pub memory_embedding_dim: Option<usize>,
    /// Maximum number of live swarm worker agents in one swarm. This is the RAM
    /// safety budget for spawning. Completed/stopped workers do not consume
    /// slots. `0` disables this configurable guard,
    /// leaving only the absolute `MAX_SWARM_MEMBERS` hard cap.
    /// Env override: `JCODE_SWARM_MAX_CONCURRENT_AGENTS`.
    #[serde(default = "default_swarm_max_concurrent_agents")]
    pub swarm_max_concurrent_agents: usize,
    /// Stalled-worker watchdog window in seconds. A running swarm worker with
    /// no streamed tokens, tool events, or task heartbeats for this long, and
    /// no tool currently executing, is flagged as stalled in swarm status and
    /// its coordinator is notified once. `0` disables the watchdog.
    /// Env override: `JCODE_SWARM_STALL_AFTER_SECS`.
    #[serde(default = "default_swarm_stall_after_secs")]
    pub swarm_stall_after_secs: u64,
    /// When the watchdog flags a worker as stalled, also queue a short nudge
    /// message into the worker's own session. Off by default.
    /// Env override: `JCODE_SWARM_STALL_NUDGE`.
    #[serde(default)]
    pub swarm_stall_nudge: bool,
}

fn default_swarm_stall_after_secs() -> u64 {
    600
}

fn default_swarm_max_concurrent_agents() -> usize {
    32
}

fn default_memory_embedding_backend() -> String {
    "local".to_string()
}

fn default_memory_jev_provider() -> String {
    "auto".to_string()
}

fn default_memory_jev_threshold() -> f32 {
    0.8
}

fn default_memory_sidecar_enabled() -> bool {
    true
}

fn default_memory_rerank_cadence() -> usize {
    3
}

fn default_memory_rerank_votes() -> usize {
    2
}

fn default_memory_rerank_min_agree() -> usize {
    2
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            swarm_model: None,
            force_swarm_defaults: false,
            swarm_model_selection: false,
            swarm_model_allowlist: Vec::new(),
            swarm_effort: None,
            swarm_root_effort: None,
            swarm_spawn_mode: SwarmSpawnMode::default(),
            memory_jev_provider: default_memory_jev_provider(),
            memory_jev_model: None,
            browser_jev_model: None,
            voice_jev_model: None,
            memory_jev_threshold: default_memory_jev_threshold(),
            memory_model: None,
            memory_sidecar_enabled: default_memory_sidecar_enabled(),
            memory_rerank_cadence: default_memory_rerank_cadence(),
            memory_rerank_votes: default_memory_rerank_votes(),
            memory_rerank_min_agree: default_memory_rerank_min_agree(),
            memory_embedding_backend: default_memory_embedding_backend(),
            memory_embedding_model: None,
            memory_embedding_base_url: None,
            memory_embedding_dim: None,
            swarm_max_concurrent_agents: default_swarm_max_concurrent_agents(),
            swarm_stall_after_secs: default_swarm_stall_after_secs(),
            swarm_stall_nudge: false,
        }
    }
}

impl AgentsConfig {
    /// Validate an agent-supplied override before resolving any provider route.
    /// Matching is exact: a bare model never authorizes another provider's route.
    pub fn validate_swarm_model_request(&self, model: Option<&str>) -> Result<(), &'static str> {
        let Some(model) = model else {
            return Ok(());
        };
        if !self.swarm_model_selection {
            return Err(
                "Agent-selected swarm models are disabled. Omit model to use the user-configured default.",
            );
        }
        if model.trim().is_empty()
            || !self
                .swarm_model_allowlist
                .iter()
                .any(|allowed| allowed == model)
        {
            return Err(
                "Requested swarm model is not in agents.swarm_model_allowlist. Omit model to use the user-configured default.",
            );
        }
        Ok(())
    }

    /// Resolve swarm mode's root effort without allowing the orchestration
    /// sentinel to recurse into itself. Unknown values use the low-effort
    /// default without invalidating other settings.
    pub fn root_effort_for_swarm(&self) -> &'static str {
        let value = self.swarm_root_effort.as_deref().unwrap_or("low").trim();
        ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .find(|level| level.eq_ignore_ascii_case(value))
            .unwrap_or("low")
    }
}

/// How swarm-created agents should be spawned.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SwarmSpawnMode {
    /// Open a visible/headed terminal window. This was the historical default.
    Visible,
    /// Create the worker in-process without opening a terminal window.
    Headless,
    /// Like headless (no terminal window), but the coordinator renders a live
    /// inline gallery viewport of each worker's streaming output.
    #[default]
    Inline,
    /// Try visible first and fall back to headless if a window cannot be opened.
    Auto,
}

impl SwarmSpawnMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "visible" | "headed" => Some(Self::Visible),
            "headless" => Some(Self::Headless),
            "inline" => Some(Self::Inline),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Canonical lowercase string for this mode (matches the config/env values).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Headless => "headless",
            Self::Inline => "inline",
            Self::Auto => "auto",
        }
    }
}
