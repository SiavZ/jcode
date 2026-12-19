// Purpose: Exercise wake mode, lifecycle hooks, sidecars, ACP profiles, tool filtering and timeout decoding.
// Invariants: Check explicit deny precedence and reject malformed timeout values while allowing zero.
// Outbound module/file tree:
// crates/jcode-base/src/config_tests/hooks_and_tools.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config/tools.rs
// ├── crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: toml [test]
use super::*;

#[test]
fn wake_mode_defaults_parses_and_env_overrides() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_WAKE_MODE");
    assert_eq!(
        Config::default().server.wake_mode,
        crate::config::WakeMode::Internal
    );
    let parsed: Config = toml::from_str("[server]\nwake_mode = \"external\"\n").unwrap();
    assert_eq!(parsed.server.wake_mode, crate::config::WakeMode::External);

    crate::env::set_var("JCODE_WAKE_MODE", "external");
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(cfg.server.wake_mode, crate::config::WakeMode::External);
    restore_env_var("JCODE_WAKE_MODE", prev);
}

#[test]
fn spawn_hook_defaults_to_none_and_parses_from_toml() {
    assert_eq!(Config::default().terminal.spawn_hook, None);

    let cfg: Config = toml::from_str("[terminal]\nspawn_hook = \"tmux new-window\"\n")
        .expect("spawn_hook should parse");
    assert_eq!(cfg.terminal.spawn_hook.as_deref(), Some("tmux new-window"));
}

#[test]
fn terminal_preferred_defaults_to_none_and_parses_from_toml() {
    assert_eq!(Config::default().terminal.preferred, None);

    let cfg: Config =
        toml::from_str("[terminal]\npreferred = \"ghostty\"\n").expect("preferred should parse");
    assert_eq!(cfg.terminal.preferred.as_deref(), Some("ghostty"));
}

#[test]
fn hooks_config_defaults_and_parses_from_toml() {
    let defaults = Config::default().hooks;
    assert_eq!(defaults.turn_start, None);
    assert_eq!(defaults.turn_end, None);
    assert_eq!(defaults.session_start, None);
    assert_eq!(defaults.session_end, None);
    assert_eq!(defaults.pre_tool, None);
    assert_eq!(defaults.post_tool, None);
    assert_eq!(defaults.pre_tool_timeout_ms, 5000);

    let cfg: Config = toml::from_str(
        "[hooks]\nturn_start = \"notify-start\"\nturn_end = \"notify-turn\"\npre_tool = \"~/bin/policy\"\npre_tool_timeout_ms = 1500\n",
    )
    .expect("hooks config should parse");
    assert_eq!(
        cfg.hooks.turn_start.as_ref().and_then(HookCommands::first),
        Some("notify-start")
    );
    assert_eq!(
        cfg.hooks.turn_end.as_ref().and_then(HookCommands::first),
        Some("notify-turn")
    );
    assert_eq!(
        cfg.hooks.pre_tool.as_ref().and_then(HookCommands::first),
        Some("~/bin/policy")
    );
    assert_eq!(cfg.hooks.pre_tool_timeout_ms, 1500);

    let cfg: Config = toml::from_str(
        "[hooks]\nturn_end = [\"notify-one --direct\", \"notify-two 'quoted arg'\"]\npre_tool = [\"policy-a\", \"policy-b\"]\n",
    )
    .expect("hook arrays should parse");
    assert_eq!(
        cfg.hooks
            .turn_end
            .as_ref()
            .expect("turn_end commands")
            .iter()
            .collect::<Vec<_>>(),
        vec!["notify-one --direct", "notify-two 'quoted arg'"]
    );
    assert_eq!(
        cfg.hooks
            .pre_tool
            .as_ref()
            .expect("pre_tool commands")
            .iter()
            .collect::<Vec<_>>(),
        vec!["policy-a", "policy-b"]
    );

    let serialized = toml::to_string(&cfg).expect("hook command arrays should serialize");
    let round_trip: Config = toml::from_str(&serialized).expect("serialized hooks should parse");
    assert_eq!(round_trip.hooks.turn_end, cfg.hooks.turn_end);
    assert_eq!(round_trip.hooks.pre_tool, cfg.hooks.pre_tool);
}

#[test]
fn test_env_override_lifecycle_hooks() {
    let _guard = crate::storage::lock_test_env();
    let prev_turn_end = jcode_env::var_os("JCODE_HOOK_TURN_END");
    let prev_timeout = jcode_env::var_os("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS");

    crate::env::set_var("JCODE_HOOK_TURN_END", "my-notifier --fast");
    crate::env::set_var("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS", "250");
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(
        cfg.hooks.turn_end.as_ref().and_then(HookCommands::first),
        Some("my-notifier --fast")
    );
    assert_eq!(cfg.hooks.pre_tool_timeout_ms, 250);

    // Empty env value disables a config-file hook.
    crate::env::set_var("JCODE_HOOK_TURN_END", " ");
    let mut cfg = Config::default();
    cfg.hooks.turn_end = Some(HookCommands::one("from-config"));
    cfg.apply_env_overrides();
    assert_eq!(cfg.hooks.turn_end, None);

    crate::env::set_var(
        "JCODE_HOOK_TURN_END",
        r#"["notify-one --direct", "notify-two 'quoted arg'"]"#,
    );
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(
        cfg.hooks.turn_end.unwrap().iter().collect::<Vec<_>>(),
        vec!["notify-one --direct", "notify-two 'quoted arg'"]
    );

    restore_env_var("JCODE_HOOK_TURN_END", prev_turn_end);
    restore_env_var("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS", prev_timeout);
}

#[test]
fn test_env_override_spawn_hook() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_SPAWN_HOOK");
    crate::env::set_var("JCODE_SPAWN_HOOK", "kitty @ launch --type=tab --");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(
        cfg.terminal.spawn_hook.as_deref(),
        Some("kitty @ launch --type=tab --")
    );

    // Empty env value disables a config-file hook.
    crate::env::set_var("JCODE_SPAWN_HOOK", "  ");
    let mut cfg = Config::default();
    cfg.terminal.spawn_hook = Some("tmux new-window".to_string());
    cfg.apply_env_overrides();
    assert_eq!(cfg.terminal.spawn_hook, None);

    restore_env_var("JCODE_SPAWN_HOOK", prev);
}

#[test]
fn test_env_override_focus_hook() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_FOCUS_HOOK");
    crate::env::set_var("JCODE_FOCUS_HOOK", "niri-focus-jcode");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(cfg.terminal.focus_hook.as_deref(), Some("niri-focus-jcode"));

    // Empty env value disables a config-file hook.
    crate::env::set_var("JCODE_FOCUS_HOOK", "");
    let mut cfg = Config::default();
    cfg.terminal.focus_hook = Some("wmctrl -a".to_string());
    cfg.apply_env_overrides();
    assert_eq!(cfg.terminal.focus_hook, None);

    restore_env_var("JCODE_FOCUS_HOOK", prev);
}

#[test]
fn test_memory_sidecar_enabled_defaults_true() {
    // The LLM precision-judge path is the only reliably productive memory mode,
    // so memory uses it by default. Users opt into the no-LLM hybrid path
    // explicitly by setting this false.
    let cfg = Config::default();
    assert!(cfg.agents.memory_sidecar_enabled);
}

#[test]
fn test_env_override_memory_sidecar() {
    let _guard = crate::storage::lock_test_env();
    let prev_model = jcode_env::var_os("JCODE_MEMORY_MODEL");
    let prev_enabled = jcode_env::var_os("JCODE_MEMORY_SIDECAR_ENABLED");
    crate::env::set_var("JCODE_MEMORY_MODEL", "claude-haiku-4");
    crate::env::set_var("JCODE_MEMORY_SIDECAR_ENABLED", "true");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert_eq!(cfg.agents.memory_model.as_deref(), Some("claude-haiku-4"));
    assert!(cfg.agents.memory_sidecar_enabled);

    restore_env_var("JCODE_MEMORY_MODEL", prev_model);
    restore_env_var("JCODE_MEMORY_SIDECAR_ENABLED", prev_enabled);
}

#[test]
fn tool_config_defaults_to_full_toolset() {
    let config = ToolConfig::default();
    let selection = config.selection();
    assert!(selection.allowed_tools.is_none());
    assert!(selection.disabled_tools.is_empty());
    assert_eq!(config.mcp_tools, McpToolsMode::Auto);
    assert_eq!(config.mcp_tools_token_threshold, 8_000);
}

#[test]
fn tool_config_mcp_exposure_env_overrides() {
    let _guard = crate::storage::lock_test_env();
    let previous_mode = jcode_env::var_os("JCODE_MCP_TOOLS");
    let previous_threshold = jcode_env::var_os("JCODE_MCP_TOOLS_TOKEN_THRESHOLD");
    crate::env::set_var("JCODE_MCP_TOOLS", "deferred");
    crate::env::set_var("JCODE_MCP_TOOLS_TOKEN_THRESHOLD", "4321");

    let mut config = Config::default();
    config.apply_env_overrides();

    assert_eq!(config.tools.mcp_tools, McpToolsMode::Deferred);
    assert_eq!(config.tools.mcp_tools_token_threshold, 4_321);
    restore_env_var("JCODE_MCP_TOOLS", previous_mode);
    restore_env_var("JCODE_MCP_TOOLS_TOKEN_THRESHOLD", previous_threshold);
}

#[test]
fn tool_config_explicit_enabled_uses_allow_list() {
    let cfg = ToolConfig {
        enabled: vec!["gmail".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();
    let allowed = selection
        .allowed_tools
        .expect("explicit enabled is an allow-list");

    assert!(allowed.contains("gmail"));
    assert!(!selection.disabled_tools.contains("gmail"));
}

#[test]
fn tool_config_all_enabled_sentinel_keeps_unrestricted_toolset() {
    let cfg = ToolConfig {
        enabled: vec!["*".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();

    assert!(selection.allowed_tools.is_none());
    assert!(!selection.disabled_tools.contains("gmail"));
}

#[test]
fn tool_config_explicit_disabled_overrides_all_enabled_sentinel() {
    let cfg = ToolConfig {
        enabled: vec!["*".to_string()],
        disabled: vec!["gmail".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();

    assert!(selection.allowed_tools.is_none());
    assert!(selection.disabled_tools.contains("gmail"));
}

#[test]
fn tool_config_acp_profile_is_the_full_toolset() {
    // Configs written before ACP parity still say `tool_profile = "acp"`.
    // That name must not restrict tools: ACP clients get everything the TUI
    // gets (todo, bg, swarm, skill_manage, web search, memory, ...).
    for profile in ["acp", "ACP", "full", ""] {
        let cfg = ToolConfig {
            profile: profile.to_string(),
            ..ToolConfig::default()
        };
        let selection = cfg.selection();
        assert!(
            selection.allowed_tools.is_none(),
            "profile {profile:?} must not be an allow-list"
        );
        assert!(selection.disabled_tools.is_empty());
    }
}

#[test]
fn tool_config_acp_profile_still_honors_explicit_lists() {
    let cfg = ToolConfig {
        profile: "acp".to_string(),
        disabled: vec!["swarm".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();
    assert!(selection.allowed_tools.is_none());
    assert!(selection.disabled_tools.contains("swarm"));
}

#[test]
fn acp_config_defaults_to_standard_profile_and_full_tools() {
    let cfg = Config::default();
    assert_eq!(cfg.acp.profile, "standard");
    assert_eq!(cfg.acp.tool_profile, "full");
}

#[test]
fn tool_config_minimal_profile_allows_core_coding_tools() {
    let cfg = ToolConfig {
        profile: "minimal".to_string(),
        ..ToolConfig::default()
    };
    let allowed = cfg
        .allowed_tools()
        .expect("minimal profile is an allow-list");

    assert!(allowed.contains("bash"));
    assert!(allowed.contains("read"));
    assert!(allowed.contains("write"));
    assert!(allowed.contains("apply_patch"));
    assert!(allowed.contains("agentgrep"));
    assert!(!allowed.contains("browser"));
    assert!(allowed.contains("edit"));
    assert!(!allowed.contains("replace"));
    assert!(!allowed.contains("swarm"));
}

#[test]
fn tool_config_explicit_enabled_and_disabled_lists_compose() {
    let cfg = ToolConfig {
        enabled: vec![
            "shell".to_string(),
            "read_file".to_string(),
            "browser".to_string(),
        ],
        disabled: vec!["browser".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();
    let allowed = selection
        .allowed_tools
        .expect("explicit enabled is an allow-list");

    assert!(allowed.contains("bash"));
    assert!(allowed.contains("read"));
    assert!(!allowed.contains("shell"));
    assert!(!allowed.contains("read_file"));
    assert!(!allowed.contains("browser"));
    assert!(selection.disabled_tools.contains("browser"));
}

#[test]
fn tool_config_none_profile_disables_all_tools() {
    let cfg = ToolConfig {
        profile: "none".to_string(),
        ..ToolConfig::default()
    };
    assert!(
        cfg.allowed_tools()
            .expect("none profile is empty")
            .is_empty()
    );
}

#[test]
fn tool_config_disabled_only_keeps_full_profile_with_deny_list() {
    let cfg = ToolConfig {
        disabled: vec!["browser".to_string(), "swarm".to_string()],
        ..ToolConfig::default()
    };
    let selection = cfg.selection();

    assert!(selection.allowed_tools.is_none());
    assert!(selection.disabled_tools.contains("browser"));
    assert!(selection.disabled_tools.contains("swarm"));
    assert!(!selection.disabled_tools.contains("gmail"));
}

#[test]
fn tool_auto_background_timeout_configuration() {
    assert_eq!(ToolConfig::default().auto_background_timeout_ms, 3_000);
    for contents in ["", "[tools]\n"] {
        let config: Config = toml::from_str(contents).unwrap();
        assert_eq!(config.tools.auto_background_timeout_ms, 3_000);
    }
    for timeout in [0_u64, 1, 1250, 60_000, u64::MAX / 2] {
        let config: Config = toml::from_str(&format!(
            "[tools]\nauto_background_timeout_ms = {timeout}\n"
        ))
        .unwrap();
        assert_eq!(config.tools.auto_background_timeout_ms, timeout);
        let roundtrip: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(roundtrip.tools.auto_background_timeout_ms, timeout);
    }
    for invalid in ["-1", "1.5", "\"3000\"", "true"] {
        assert!(
            toml::from_str::<Config>(&format!(
                "[tools]\nauto_background_timeout_ms = {invalid}\n"
            ))
            .is_err()
        );
    }
}

#[test]
fn browser_handoff_defaults_off_and_roundtrips() {
    for contents in ["", "[tools]\n"] {
        let config: Config = toml::from_str(contents).unwrap();
        assert!(!config.tools.browser_handoff);
    }
    for enabled in [false, true] {
        let config: Config =
            toml::from_str(&format!("[tools]\nbrowser_handoff = {enabled}\n")).unwrap();
        assert_eq!(config.tools.browser_handoff, enabled);
        let restored: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(restored.tools.browser_handoff, enabled);
    }
}
