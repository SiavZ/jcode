// Purpose: Apply feature switches, worker limits, terminal commands and lifecycle hook overrides.
// Invariants: Keep explicit empty hook values distinct from missing overrides and support both lists and single commands.
// Outbound module/file tree:
// crates/jcode-base/src/config/env_overrides/agents.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde [runtime]
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/config/env_overrides/agents.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// └── crates/jcode-base/src/config_tests/reload.rs
use super::*;

impl Config {
    #[expect(
        clippy::collapsible_if,
        reason = "Environment override parsing is intentionally explicit and grouped by config area"
    )]
    pub(super) fn apply_agent_overrides(&mut self) {
        // Features
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.memory = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.swarm = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_ENABLE_MERMAID") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.mermaid = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_CHECK_UPDATES") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.check_updates = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_AUTO_POKE") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.auto_poke = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MESSAGE_TIMESTAMPS") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.message_timestamps = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_PERSIST_MEMORY_INJECTIONS") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.persist_memory_injections = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_KV_CACHE_MISS_NOTICES") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.features.kv_cache_miss_notices = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_UPDATE_CHANNEL")
            && let Some(channel) = UpdateChannel::parse(&v)
        {
            self.features.update_channel = channel;
        }

        // Agents (spawned helper sessions)
        if let Ok(value) = jcode_env::var("JCODE_SWARM_FORCE_DEFAULTS")
            && let Some(enabled) = parse_env_bool(&value)
        {
            self.agents.force_swarm_defaults = enabled;
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_MODEL") {
            let trimmed = v.trim();
            self.agents.swarm_model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_EFFORT") {
            let trimmed = v.trim();
            self.agents.swarm_effort = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(value) = jcode_env::var("JCODE_SWARM_ROOT_EFFORT") {
            let value = value.trim();
            self.agents.swarm_root_effort = (!value.is_empty()).then(|| value.to_string());
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_SPAWN_MODE") {
            if let Some(parsed) = SwarmSpawnMode::parse(&v) {
                self.agents.swarm_spawn_mode = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_MAX_CONCURRENT_AGENTS") {
            if let Ok(parsed) = v.trim().parse::<usize>() {
                self.agents.swarm_max_concurrent_agents = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_STALL_AFTER_SECS") {
            if let Ok(parsed) = v.trim().parse::<u64>() {
                self.agents.swarm_stall_after_secs = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_SWARM_STALL_NUDGE") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.agents.swarm_stall_nudge = true,
                "0" | "false" | "no" | "off" => self.agents.swarm_stall_nudge = false,
                _ => {}
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_JEV_PROVIDER") {
            self.agents.memory_jev_provider = v.trim().to_ascii_lowercase();
        }
        for (key, target) in [
            ("JCODE_MEMORY_JEV_MODEL", &mut self.agents.memory_jev_model),
            (
                "JCODE_BROWSER_JEV_MODEL",
                &mut self.agents.browser_jev_model,
            ),
            ("JCODE_VOICE_JEV_MODEL", &mut self.agents.voice_jev_model),
        ] {
            if let Ok(value) = jcode_env::var(key) {
                let value = value.trim();
                *target = (!value.is_empty()).then(|| value.to_string());
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_MODEL") {
            let trimmed = v.trim();
            self.agents.memory_model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_SIDECAR_ENABLED") {
            if let Some(parsed) = parse_env_bool(&v) {
                self.agents.memory_sidecar_enabled = parsed;
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_EMBEDDING_BACKEND") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.agents.memory_embedding_backend = trimmed.to_string();
            }
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_EMBEDDING_MODEL") {
            let trimmed = v.trim();
            self.agents.memory_embedding_model = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_EMBEDDING_BASE_URL") {
            let trimmed = v.trim();
            self.agents.memory_embedding_base_url = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_MEMORY_EMBEDDING_DIM") {
            if let Ok(parsed) = v.trim().parse::<usize>() {
                self.agents.memory_embedding_dim = Some(parsed);
            }
        }

        // Terminal spawning
        if let Ok(v) = jcode_env::var("JCODE_SPAWN_HOOK") {
            let trimmed = v.trim();
            // An explicitly empty env value disables a config-file hook.
            self.terminal.spawn_hook = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Ok(v) = jcode_env::var("JCODE_FOCUS_HOOK") {
            let trimmed = v.trim();
            // An explicitly empty env value disables a config-file hook.
            self.terminal.focus_hook = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }

        // Lifecycle hooks. Empty env values disable config-file hooks.
        fn hook_env_override(slot: &mut Option<HookCommands>, key: &str) {
            if let Ok(v) = jcode_env::var(key) {
                let trimmed = v.trim();
                *slot = if trimmed.is_empty() {
                    None
                } else if trimmed.starts_with('[') {
                    #[derive(serde::Deserialize)]
                    struct HookOverride {
                        commands: HookCommands,
                    }

                    toml::from_str::<HookOverride>(&format!("commands = {trimmed}"))
                        .map(|parsed| parsed.commands)
                        .ok()
                        .or_else(|| Some(HookCommands::one(trimmed)))
                } else {
                    Some(HookCommands::one(trimmed))
                };
            }
        }
        hook_env_override(&mut self.hooks.turn_start, "JCODE_HOOK_TURN_START");
        hook_env_override(&mut self.hooks.turn_end, "JCODE_HOOK_TURN_END");
        hook_env_override(&mut self.hooks.session_start, "JCODE_HOOK_SESSION_START");
        hook_env_override(&mut self.hooks.session_end, "JCODE_HOOK_SESSION_END");
        hook_env_override(&mut self.hooks.pre_tool, "JCODE_HOOK_PRE_TOOL");
        hook_env_override(
            &mut self.hooks.pre_tool_transform,
            "JCODE_HOOK_PRE_TOOL_TRANSFORM",
        );
        if let Ok(v) = jcode_env::var("JCODE_HOOK_PRE_TOOL_TRANSFORM_TIMEOUT_MS")
            && let Ok(parsed) = v.trim().parse::<u64>()
        {
            self.hooks.pre_tool_transform_timeout_ms = parsed;
        }
        hook_env_override(&mut self.hooks.post_tool, "JCODE_HOOK_POST_TOOL");
        hook_env_override(
            &mut self.hooks.swarm_member_start,
            "JCODE_HOOK_SWARM_MEMBER_START",
        );
        hook_env_override(
            &mut self.hooks.swarm_member_end,
            "JCODE_HOOK_SWARM_MEMBER_END",
        );
        hook_env_override(
            &mut self.hooks.post_tool_feedback,
            "JCODE_HOOK_POST_TOOL_FEEDBACK",
        );
        if let Ok(v) = jcode_env::var("JCODE_HOOK_POST_TOOL_FEEDBACK_TIMEOUT_MS")
            && let Ok(parsed) = v.trim().parse::<u64>()
        {
            self.hooks.post_tool_feedback_timeout_ms = parsed;
        }
        if let Ok(v) = jcode_env::var("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS") {
            if let Ok(parsed) = v.trim().parse::<u64>() {
                self.hooks.pre_tool_timeout_ms = parsed;
            }
        }
    }
}
