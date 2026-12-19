// Purpose: Exercise speech endpoint reloads, feature opt-ins, swarm limits and model selection with shared environment fixtures.
// Invariants: Restore prior settings and require explicit opt-in and exact route matching for swarm model selection.
// Outbound module/file tree:
// crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/config_latex_tests.rs
// ├── crates/jcode-base/src/config_preference_tests.rs
// ├── crates/jcode-base/src/config_tests/default_provider.rs
// ├── crates/jcode-base/src/config_tests/display.rs
// ├── crates/jcode-base/src/config_tests/hooks_and_tools.rs
// ├── crates/jcode-base/src/config_tests/persistence.rs
// ├── crates/jcode-base/src/config_tests/reload.rs
// ├── crates/jcode-base/src/config_tests_additional_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: toml [test]
use super::{
    AmbientConfig, Config, DiffDisplayMode, DisplayConfig, HookCommands, LatexRenderingMode,
    McpToolsMode, ProviderConfig, SessionPickerResumeAction, SwarmSpawnMode, ToolConfig,
    environment::config_env_fingerprint,
};
use std::ffi::OsString;
use std::path::Path;

fn restore_env_var(key: &str, previous: Option<OsString>) {
    if let Some(previous) = previous {
        crate::env::set_var(key, previous);
    } else {
        crate::env::remove_var(key);
    }
}

#[test]
fn jarvis_speech_endpoint_override_and_cache_fingerprint() {
    let _guard = crate::storage::lock_test_env();
    struct Restore(Option<OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            restore_env_var("JCODE_JARVIS_SPEECH_ENDPOINT", self.0.take());
        }
    }
    let _restore = Restore(jcode_env::var_os("JCODE_JARVIS_SPEECH_ENDPOINT"));
    crate::env::remove_var("JCODE_JARVIS_SPEECH_ENDPOINT");
    let before = config_env_fingerprint();
    crate::env::set_var(
        "JCODE_JARVIS_SPEECH_ENDPOINT",
        "http://127.0.0.1:8765/v1/audio/speech",
    );
    assert_ne!(before, config_env_fingerprint());
    let mut config: Config =
        toml::from_str("[jarvis.speech]\nendpoint = 'http://old.example/tts'").unwrap();
    config.apply_env_overrides();
    assert_eq!(
        config.jarvis.speech.endpoint.as_deref(),
        Some("http://127.0.0.1:8765/v1/audio/speech")
    );
    crate::env::set_var("JCODE_JARVIS_SPEECH_ENDPOINT", "");
    config.apply_env_overrides();
    assert_eq!(config.jarvis.speech.endpoint.as_deref(), Some(""));
}

struct GeminiConfigEnv {
    _home: tempfile::TempDir,
    previous: Vec<(&'static str, Option<OsString>)>,
}

impl GeminiConfigEnv {
    fn new() -> Self {
        let previous = [
            "JCODE_HOME",
            "JCODE_GEMINI_FORCE_OAUTH",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_PROJECT_ID",
        ]
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect();
        let home = tempfile::tempdir().unwrap();
        crate::env::set_var("JCODE_HOME", home.path());
        for key in [
            "JCODE_GEMINI_FORCE_OAUTH",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_PROJECT_ID",
        ] {
            crate::env::remove_var(key);
        }
        Config::invalidate_cache();
        Self {
            _home: home,
            previous,
        }
    }
}

impl Drop for GeminiConfigEnv {
    fn drop(&mut self) {
        for (key, previous) in self.previous.drain(..) {
            restore_env_var(key, previous);
        }
        Config::invalidate_cache();
    }
}

#[test]
fn swarm_stall_watchdog_defaults_and_parses() {
    let defaults = Config::default().agents;
    assert_eq!(defaults.swarm_stall_after_secs, 600);
    assert!(!defaults.swarm_stall_nudge);

    let cfg: Config =
        toml::from_str("[agents]\nswarm_stall_after_secs = 0\nswarm_stall_nudge = true\n")
            .expect("stall watchdog settings should parse");
    assert_eq!(cfg.agents.swarm_stall_after_secs, 0);
    assert!(cfg.agents.swarm_stall_nudge);
}

#[test]
fn swarm_max_concurrent_agents_defaults_to_safe_live_worker_budget() {
    // Keep enough parallelism for deep fan-out without allowing recursive ad hoc
    // spawns to grow until the 1000-member hard cap exhausts machine memory.
    assert_eq!(Config::default().agents.swarm_max_concurrent_agents, 32);
}

#[test]
fn mermaid_feature_defaults_on_and_parses_false() {
    assert!(Config::default().features.mermaid);

    let cfg: Config =
        toml::from_str("[features]\nmermaid = false\n").expect("features.mermaid should parse");
    assert!(!cfg.features.mermaid);
}

#[test]
fn mermaid_environment_override_uses_standard_boolean_values() {
    let _guard = crate::storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_ENABLE_MERMAID");
    crate::env::set_var("JCODE_ENABLE_MERMAID", "off");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert!(!cfg.features.mermaid);

    restore_env_var("JCODE_ENABLE_MERMAID", previous);
}

#[test]
fn auto_poke_feature_defaults_on_and_parses_false() {
    assert!(Config::default().features.auto_poke);

    let cfg: Config =
        toml::from_str("[features]\nauto_poke = false\n").expect("features.auto_poke should parse");
    assert!(!cfg.features.auto_poke);
}

#[test]
fn todo_gate_diagnostics_defaults_off_and_requires_explicit_opt_in() {
    assert!(!Config::default().features.todo_gate_diagnostics);
    let omitted: Config = toml::from_str("[features]\nauto_poke = true\n").unwrap();
    assert!(!omitted.features.todo_gate_diagnostics);
    for enabled in [true, false] {
        let cfg: Config =
            toml::from_str(&format!("[features]\ntodo_gate_diagnostics = {enabled}\n")).unwrap();
        assert_eq!(cfg.features.todo_gate_diagnostics, enabled);
    }
}

#[test]
fn todo_gate_digest_defaults_off_and_requires_explicit_opt_in() {
    assert!(!Config::default().features.todo_gate_digest);
    let omitted: Config = toml::from_str("[features]\nauto_poke = true\n").unwrap();
    assert!(!omitted.features.todo_gate_digest);
    let enabled: Config = toml::from_str("[features]\ntodo_gate_digest = true\n").unwrap();
    assert!(enabled.features.todo_gate_digest);
    assert!(enabled.features.auto_poke);
    let disabled: Config = toml::from_str("[features]\ntodo_gate_digest = false\n").unwrap();
    assert!(!disabled.features.todo_gate_digest);
}

#[test]
fn auto_poke_toggle_key_defaults_parses_and_reports_disabled() {
    assert_eq!(Config::default().keybindings.auto_poke_toggle, "ctrl+p");

    let remapped: Config = toml::from_str("[keybindings]\nauto_poke_toggle = \"alt+p\"\n")
        .expect("keybindings.auto_poke_toggle should parse");
    assert_eq!(remapped.keybindings.auto_poke_toggle, "alt+p");

    let disabled: Config = toml::from_str("[keybindings]\nauto_poke_toggle = \"\"\n")
        .expect("an empty auto-poke toggle should parse");
    assert!(disabled.keybindings.auto_poke_toggle.is_empty());
    assert!(
        disabled
            .display_string()
            .contains("- Auto-poke toggle: `disabled`")
    );
}

#[test]
fn auto_poke_environment_override_uses_standard_boolean_values() {
    let _guard = crate::storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_AUTO_POKE");
    crate::env::set_var("JCODE_AUTO_POKE", "off");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert!(!cfg.features.auto_poke);

    restore_env_var("JCODE_AUTO_POKE", previous);
}

#[path = "config_latex_tests.rs"]
mod latex;

#[test]
fn swarm_max_concurrent_agents_parses_and_allows_zero_for_unbounded() {
    let cfg: Config = toml::from_str("[agents]\nswarm_max_concurrent_agents = 64\n")
        .expect("swarm_max_concurrent_agents should parse");
    assert_eq!(cfg.agents.swarm_max_concurrent_agents, 64);

    let cfg: Config = toml::from_str("[agents]\nswarm_max_concurrent_agents = 0\n")
        .expect("zero should parse (disables the configurable live-agent guard)");
    assert_eq!(cfg.agents.swarm_max_concurrent_agents, 0);
}

#[test]
fn swarm_spawn_mode_parses_supported_values() {
    let cfg: Config = toml::from_str("[agents]\nswarm_spawn_mode = \"headless\"\n")
        .expect("headless swarm_spawn_mode should parse");
    assert_eq!(cfg.agents.swarm_spawn_mode, SwarmSpawnMode::Headless);

    let cfg: Config = toml::from_str("[agents]\nswarm_spawn_mode = \"auto\"\n")
        .expect("auto swarm_spawn_mode should parse");
    assert_eq!(cfg.agents.swarm_spawn_mode, SwarmSpawnMode::Auto);

    let cfg: Config = toml::from_str("[agents]\nswarm_spawn_mode = \"visible\"\n")
        .expect("visible swarm_spawn_mode should parse");
    assert_eq!(cfg.agents.swarm_spawn_mode, SwarmSpawnMode::Visible);
}

#[test]
fn retired_swarm_strip_settings_are_ignored() {
    for layout in ["vertical", "horizontal", "obsolete"] {
        let cfg: Config = toml::from_str(&format!(
            "[agents]\nswarm_strip_layout = {layout:?}\nswarm_gallery_max_pct = 40\nswarm_spawn_mode = \"headless\"\n"
        ))
        .expect("retired swarm settings should be ignored in existing configs");
        assert_eq!(cfg.agents.swarm_spawn_mode, SwarmSpawnMode::Headless);

        let serialized = toml::to_string(&cfg).expect("config should serialize");
        assert!(!serialized.contains("swarm_strip_layout"));
        assert!(!serialized.contains("swarm_gallery_max_pct"));
    }
}

#[test]
fn swarm_spawn_mode_rejects_invalid_values() {
    let result = toml::from_str::<Config>("[agents]\nswarm_spawn_mode = \"background\"\n");
    assert!(result.is_err());
}

#[test]
fn swarm_spawn_mode_as_str_round_trips() {
    for mode in [
        SwarmSpawnMode::Visible,
        SwarmSpawnMode::Headless,
        SwarmSpawnMode::Auto,
    ] {
        assert_eq!(SwarmSpawnMode::parse(mode.as_str()), Some(mode));
    }
}

#[test]
fn test_env_override_swarm_spawn_mode() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_SWARM_SPAWN_MODE");
    crate::env::set_var("JCODE_SWARM_SPAWN_MODE", "headless");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert_eq!(cfg.agents.swarm_spawn_mode, SwarmSpawnMode::Headless);

    restore_env_var("JCODE_SWARM_SPAWN_MODE", prev);
}

#[test]
fn test_env_override_swarm_model() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_SWARM_MODEL");
    crate::env::set_var("JCODE_SWARM_MODEL", "claude-opus-4-6");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert_eq!(cfg.agents.swarm_model.as_deref(), Some("claude-opus-4-6"));

    // Empty value clears the override back to "inherit".
    crate::env::set_var("JCODE_SWARM_MODEL", "  ");
    let mut cfg = Config::default();
    cfg.agents.swarm_model = Some("preset".to_string());
    cfg.apply_env_overrides();
    assert_eq!(cfg.agents.swarm_model, None);

    restore_env_var("JCODE_SWARM_MODEL", prev);
}

#[test]
fn swarm_model_selection_defaults_off_even_with_an_allowlist() {
    let agents = Config::default().agents;
    assert!(!agents.swarm_model_selection);
    assert!(agents.swarm_model_allowlist.is_empty());
    assert!(agents.validate_swarm_model_request(None).is_ok());
    for model in [
        "inherit",
        "coordinator",
        "",
        "  ",
        "claude-api:claude-opus-4-8",
    ] {
        assert!(agents.validate_swarm_model_request(Some(model)).is_err());
    }
    let cfg: Config =
        toml::from_str("[agents]\nswarm_model_allowlist = [\"claude-api:claude-opus-4-8\"]\n")
            .unwrap();
    assert!(
        cfg.agents
            .validate_swarm_model_request(Some("claude-api:claude-opus-4-8"))
            .is_err()
    );
}

#[test]
fn swarm_model_selection_requires_opt_in_and_exact_route_match() {
    let cfg: Config = toml::from_str(
        "[agents]\nswarm_model_selection = true\nswarm_model_allowlist = [\"claude:claude-opus-4-8\"]\n"
    ).unwrap();
    assert!(cfg.agents.validate_swarm_model_request(None).is_ok());
    assert!(
        cfg.agents
            .validate_swarm_model_request(Some("claude:claude-opus-4-8"))
            .is_ok()
    );
    for model in [
        "claude-api:claude-opus-4-8",
        "claude-opus-4-8",
        "Claude:claude-opus-4-8",
        "claude:claude-opus-4-8 ",
        "inherit",
        "",
        "  ",
    ] {
        assert!(
            cfg.agents
                .validate_swarm_model_request(Some(model))
                .is_err(),
            "{model:?}"
        );
    }
    let cfg: Config = toml::from_str("[agents]\nswarm_model_selection = true\n").unwrap();
    assert!(
        cfg.agents
            .validate_swarm_model_request(Some("claude:claude-opus-4-8"))
            .is_err()
    );
}

#[test]
fn swarm_effort_parses_from_toml_and_env_override() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_SWARM_EFFORT");
    restore_env_var("JCODE_SWARM_EFFORT", None);

    // Public config-file interface (#1165).
    let cfg: Config =
        toml::from_str("[agents]\nswarm_model = \"claude-opus-5\"\nswarm_effort = \"medium\"\n")
            .expect("config with swarm_effort parses");
    assert_eq!(cfg.agents.swarm_effort.as_deref(), Some("medium"));
    assert_eq!(Config::default().agents.swarm_effort, None);

    crate::env::set_var("JCODE_SWARM_EFFORT", "low");
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(cfg.agents.swarm_effort.as_deref(), Some("low"));

    crate::env::set_var("JCODE_SWARM_EFFORT", " ");
    let mut cfg = Config::default();
    cfg.agents.swarm_effort = Some("preset".to_string());
    cfg.apply_env_overrides();
    assert_eq!(cfg.agents.swarm_effort, None);

    restore_env_var("JCODE_SWARM_EFFORT", prev);
}

#[path = "config_tests_additional_tests.rs"]
mod additional_hibernation_environment_override_accepts_seconds_and_zero_but_not_invalid_values;
#[path = "config_tests/default_provider.rs"]
mod default_provider;
#[path = "config_preference_tests.rs"]
mod preferences;

#[path = "config_tests/display.rs"]
mod display;
#[path = "config_tests/hooks_and_tools.rs"]
mod hooks_and_tools;
#[path = "config_tests/persistence.rs"]
mod persistence;
#[path = "config_tests/reload.rs"]
mod reload;
