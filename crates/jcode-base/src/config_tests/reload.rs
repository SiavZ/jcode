// Purpose: Test generated defaults, file edits, trust revocation, provider context limits and cache generation changes.
// Invariants: Inspect every override module for environment keys and verify qualified model names retain configured limits.
// Outbound module/file tree:
// crates/jcode-base/src/config_tests/reload.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/config_trust.rs
// ├── crates/jcode-base/src/config/default_file.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config/env_overrides/agents.rs
// ├── crates/jcode-base/src/config/env_overrides/services.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: toml [test]
use super::*;
use crate::config::{
    NamedProviderConfig, NamedProviderModelConfig, cache::populate_context_limits_from_config_ref,
};

#[test]
fn test_generated_default_config_has_expected_user_defaults() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let path = Config::create_default_config_file().expect("create default config file");
    let content = std::fs::read_to_string(path).expect("read default config file");

    assert!(
        toml::from_str::<Config>(&content)
            .unwrap()
            .provider
            .openai_reasoning_effort
            .is_none(),
        "generated config must not override per-model defaults"
    );
    assert!(
        content.contains("openai_service_tier = \"priority\""),
        "generated default config should enable OpenAI fast mode"
    );
    assert!(
        content.contains("[tools]") && content.contains("profile = \"full\""),
        "generated default config should document tool profiles"
    );
    assert!(
        content.contains("[acp]") && content.contains("tool_profile = \"full\""),
        "generated default config should document ACP profile settings"
    );
    assert!(
        content.contains("[agents]") && content.contains("swarm_spawn_mode = \"inline\""),
        "generated default config should document agent spawn defaults"
    );
    assert!(
        content.contains("memory_model = \"gpt-5.6-luna\"")
            && content.contains("reasoning effort \"none\""),
        "generated default config should document the Luna memory sidecar default"
    );

    // Effort keys come from the per-platform keybinding registry; the template
    // placeholders must always be substituted.
    assert!(
        !content.contains("@EFFORT_INCREASE@") && !content.contains("@EFFORT_DECREASE@"),
        "generated default config should substitute effort key placeholders"
    );
    let expected_increase = if cfg!(target_os = "macos") {
        "effort_increase = \"cmd+right\""
    } else {
        "effort_increase = \"alt+right\""
    };
    assert!(
        content.contains(expected_increase),
        "generated default config should use the platform effort_increase default"
    );

    // The generated file must always be valid TOML for the current Config schema.
    let parsed: Config =
        toml::from_str(&content).expect("generated default config should parse as Config");
    assert_eq!(parsed.agents.swarm_spawn_mode, SwarmSpawnMode::Inline);
    assert!(
        parsed.display.show_thinking,
        "freshly created user config should request model reasoning"
    );
    assert_eq!(
        parsed.display.reasoning_display(),
        jcode_config_types::ReasoningDisplayMode::Full,
        "freshly created user config should show the full reasoning trace"
    );

    if let Some(prev) = prev_home {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn global_config_cache_reloads_after_manual_file_edit() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();

    let path = Config::path().expect("config path");
    std::fs::create_dir_all(path.parent().expect("config parent")).expect("create config parent");
    std::fs::write(&path, "[display]\ncentered = false\n").expect("write initial config");

    assert!(!crate::config::config().display.centered);

    // Different length as well as mtime so the metadata fingerprint notices the
    // manual edit even on filesystems with coarse timestamp resolution.
    std::fs::write(&path, "[display]\ncentered = true\n# edited\n").expect("edit config");

    assert!(crate::config::config().display.centered);

    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn config_save_invalidates_global_config_cache() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();

    let mut cfg = Config::default();
    cfg.display.centered = false;
    cfg.save().expect("save initial config");
    assert!(!crate::config::config().display.centered);

    cfg.display.centered = true;
    cfg.save().expect("save updated config");
    assert!(crate::config::config().display.centered);

    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn config_env_fingerprint_ignores_runtime_only_jcode_vars() {
    let _guard = crate::storage::lock_test_env();
    let prev_runtime_provider = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");
    let prev_active_provider = jcode_env::var_os("JCODE_ACTIVE_PROVIDER");
    let prev_display_centered = jcode_env::var_os("JCODE_DISPLAY_CENTERED");

    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    crate::env::remove_var("JCODE_ACTIVE_PROVIDER");
    crate::env::remove_var("JCODE_DISPLAY_CENTERED");
    let baseline = config_env_fingerprint();

    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "openai");
    crate::env::set_var("JCODE_ACTIVE_PROVIDER", "openai");
    assert_eq!(baseline, config_env_fingerprint());

    crate::env::set_var("JCODE_DISPLAY_CENTERED", "1");
    assert_ne!(baseline, config_env_fingerprint());

    restore_env_var("JCODE_RUNTIME_PROVIDER", prev_runtime_provider);
    restore_env_var("JCODE_ACTIVE_PROVIDER", prev_active_provider);
    restore_env_var("JCODE_DISPLAY_CENTERED", prev_display_centered);
}

// Changing the resume override must invalidate the cached configuration.
#[test]
fn config_cache_reloads_after_resume_open_elsewhere_changes() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_resume = jcode_env::var_os("JCODE_RESUME_OPEN_ELSEWHERE");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("JCODE_RESUME_OPEN_ELSEWHERE", "off");
    Config::invalidate_cache();

    let before = crate::config::config().display.resume_open_elsewhere;
    crate::env::set_var("JCODE_RESUME_OPEN_ELSEWHERE", "replace");
    let after = crate::config::config().display.resume_open_elsewhere;

    // Restore process-wide state before checking the result, even on failure.
    restore_env_var("JCODE_HOME", prev_home);
    restore_env_var("JCODE_RESUME_OPEN_ELSEWHERE", prev_resume);
    Config::invalidate_cache();

    assert_eq!(before, jcode_config_types::ResumeOpenElsewhere::Off);
    assert_eq!(after, jcode_config_types::ResumeOpenElsewhere::Replace);
}

#[test]
fn config_env_fingerprint_tracks_every_apply_env_override_var() {
    let override_source = concat!(
        include_str!("../config/env_overrides.rs"),
        include_str!("../config/env_overrides/agents.rs"),
        include_str!("../config/env_overrides/services.rs"),
    );
    let mut missing = Vec::new();

    for line in override_source.lines() {
        let Some(start) = line.find("jcode_env::var(\"") else {
            continue;
        };
        let rest = &line[start + "jcode_env::var(\"".len()..];
        let Some(end) = rest.find('"') else {
            continue;
        };
        let key = &rest[..end];
        if !crate::config::environment::CONFIG_ENV_KEYS.contains(&key) {
            missing.push(key.to_string());
        }
    }

    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "CONFIG_ENV_KEYS must include every env var read by Config::apply_env_overrides; missing: {missing:?}"
    );
}

#[test]
fn cached_external_auth_trust_observes_manual_revocation() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();

    let auth_file = dir.path().join("external-auth.json");
    std::fs::write(&auth_file, "{}\n").expect("write external auth file");
    Config::allow_external_auth_source_for_path("test_source", &auth_file)
        .expect("trust external auth path");
    assert!(Config::external_auth_source_allowed_for_path_cached(
        "test_source",
        &auth_file
    ));

    let path = Config::path().expect("config path");
    std::fs::write(
        &path,
        "[auth]\ntrusted_external_source_paths = []\n# manually revoked\n",
    )
    .expect("manually revoke external auth trust");

    assert!(!Config::external_auth_source_allowed_for_path_cached(
        "test_source",
        &auth_file
    ));

    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn populate_context_limits_from_config_ref_seeds_global_cache() {
    // Regression test for issue #366: a named OpenAI-compatible provider with a
    // per-model `context_window` must be honored by the global context-limit
    // resolution path, not just the provider instance's own context_window().
    let model_id = "issue366-custom-gateway-model";
    let mut cfg = Config::default();
    cfg.providers.insert(
        "issue366-gateway".to_string(),
        NamedProviderConfig {
            base_url: "https://gateway.example.test/v1".to_string(),
            models: vec![NamedProviderModelConfig {
                id: model_id.to_string(),
                reasoning: None,
                reasoning_effort: None,
                context_window: Some(1_000_000),
                input: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );

    populate_context_limits_from_config_ref(&cfg);

    assert_eq!(
        crate::provider::context_limit_for_model(model_id),
        Some(1_000_000),
        "global context-limit resolution should respect named provider context_window"
    );
}

#[test]
fn populate_context_limits_from_config_seeds_qualified_runtime_model_shapes() {
    // Regression test for issue #421: the runtime request model can be
    // provider-qualified (`cachyai-a2000:qwen...`) or a slash path served by
    // llama.cpp (`ornith-box-1:/opt/models/ornith-1.0-35b-Q4_K_M.gguf`). The
    // configured context_window must resolve for every shape, not just the
    // bare id, otherwise budgeting falls back to the 200K default and
    // over-sends context.
    let mut cfg = Config::default();
    cfg.providers.insert(
        "issue421-gateway".to_string(),
        NamedProviderConfig {
            base_url: "http://10.15.15.53:8080/v1".to_string(),
            models: vec![
                NamedProviderModelConfig {
                    id: "issue421-qwen-128k".to_string(),
                    reasoning: None,
                    reasoning_effort: None,
                    context_window: Some(131_072),
                    input: Vec::new(),
                    ..Default::default()
                },
                NamedProviderModelConfig {
                    id: "/opt/models/issue421-ornith-35b-q4.gguf".to_string(),
                    reasoning: None,
                    reasoning_effort: None,
                    context_window: Some(131_072),
                    input: Vec::new(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    );

    populate_context_limits_from_config_ref(&cfg);

    // Bare id.
    assert_eq!(
        crate::provider::context_limit_for_model("issue421-qwen-128k"),
        Some(131_072)
    );
    // Profile-qualified spec, as persisted by session restore.
    assert_eq!(
        crate::provider::context_limit_for_model("issue421-gateway:issue421-qwen-128k"),
        Some(131_072),
        "profile-qualified model spec must resolve the configured context_window"
    );
    // Slash-path model id: the lookup reduces to the slash base.
    assert_eq!(
        crate::provider::context_limit_for_model("/opt/models/issue421-ornith-35b-q4.gguf"),
        Some(131_072),
        "slash-path model id must resolve the configured context_window"
    );
    // Profile-qualified slash-path spec, exactly as reported in issue #421.
    assert_eq!(
        crate::provider::context_limit_for_model(
            "issue421-gateway:/opt/models/issue421-ornith-35b-q4.gguf"
        ),
        Some(131_072),
        "profile-qualified slash-path spec must resolve the configured context_window"
    );
}

#[test]
fn config_reload_generation_increments_on_cache_invalidation() {
    let before = crate::config::config_reload_generation();
    crate::config::invalidate_config_cache();
    let after = crate::config::config_reload_generation();
    assert!(
        after > before,
        "invalidate_config_cache must bump the reload generation ({before} -> {after})"
    );
}
