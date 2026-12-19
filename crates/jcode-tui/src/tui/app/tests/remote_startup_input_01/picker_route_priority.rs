// Purpose: Check Copilot, Comtegra and Bedrock mappings and recommended model order.
// Invariants: Use configured provider routes and preserve recommendation priority across the picker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/provider_env.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn test_model_picker_copilot_models_have_copilot_route() {
    let mut app = create_test_app();
    configure_test_remote_models_with_copilot(&mut app);

    app.open_model_picker();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");

    // grok-code-fast-1 is NOT in ALL_CLAUDE_MODELS or ALL_OPENAI_MODELS,
    // so it should get a copilot route
    let grok_entry = picker
        .entries
        .iter()
        .find(|m| m.name == "grok-code-fast-1")
        .expect("grok-code-fast-1 should be in picker");

    assert!(
        grok_entry.options.iter().any(|r| r.api_method == "copilot"),
        "grok-code-fast-1 should have a copilot route, got: {:?}",
        grok_entry.options
    );
}

#[test]
fn test_model_picker_remote_comtegra_model_uses_comtegra_route_not_copilot() {
    let _lock = crate::storage::lock_test_env();
    let _provider_env = ProviderEnvGuard::clear();
    let prev_key = jcode_env::var("COMTEGRA_API_KEY").ok();
    crate::env::set_var("COMTEGRA_API_KEY", "test-key");

    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_available_entries = vec!["glm-51-nvfp4".to_string()];

    app.open_model_picker();

    match prev_key {
        Some(value) => crate::env::set_var("COMTEGRA_API_KEY", value),
        None => crate::env::remove_var("COMTEGRA_API_KEY"),
    }

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");
    let glm_entry = picker
        .entries
        .iter()
        .find(|m| m.name == "glm-51-nvfp4")
        .expect("glm-51-nvfp4 should be in picker");

    assert!(
        glm_entry.options.iter().any(|r| {
            r.provider == "Comtegra GPU Cloud"
                && r.api_method == "openai-compatible:comtegra"
                && r.available
        }),
        "glm route should be Comtegra/api key, got: {:?}",
        glm_entry.options
    );
    assert!(
        !glm_entry.options.iter().any(|r| r.api_method == "copilot"),
        "glm route should not fall back to Copilot, got: {:?}",
        glm_entry.options
    );
}

#[test]
fn test_model_picker_remote_bedrock_model_has_bedrock_route_when_configured() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var("JCODE_HOME").ok();
    let prev_key = jcode_env::var(crate::provider::bedrock::API_KEY_ENV).ok();
    let prev_region = jcode_env::var(crate::provider::bedrock::REGION_ENV).ok();
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path().display().to_string());
    crate::env::set_var(crate::provider::bedrock::API_KEY_ENV, "test-bedrock-key");
    crate::env::set_var(crate::provider::bedrock::REGION_ENV, "us-east-2");
    crate::auth::AuthStatus::invalidate_cache();

    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_available_entries = vec!["us.amazon.nova-micro-v1:0".to_string()];

    app.open_model_picker();

    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    match prev_key {
        Some(value) => crate::env::set_var(crate::provider::bedrock::API_KEY_ENV, value),
        None => crate::env::remove_var(crate::provider::bedrock::API_KEY_ENV),
    }
    match prev_region {
        Some(value) => crate::env::set_var(crate::provider::bedrock::REGION_ENV, value),
        None => crate::env::remove_var(crate::provider::bedrock::REGION_ENV),
    }
    crate::auth::AuthStatus::invalidate_cache();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");
    let nova_entry = picker
        .entries
        .iter()
        .find(|m| m.name == "us.amazon.nova-micro-v1:0")
        .expect("Bedrock Nova model should be in picker");

    assert!(
        nova_entry
            .options
            .iter()
            .any(|r| { r.provider == "AWS Bedrock" && r.api_method == "bedrock" && r.available }),
        "Bedrock route should be available with credentials, got: {:?}",
        nova_entry.options
    );
}

#[test]
fn test_model_picker_preserves_recommendation_priority_order() {
    let _env_guard = crate::storage::lock_test_env();
    let _restore = EnvRestoreGuard::capture(["JCODE_HOME"]);
    let home = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", home.path());
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);

    app.open_model_picker();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");

    let model_names: Vec<&str> = picker.entries.iter().map(|m| m.name.as_str()).collect();
    let openai_default = jcode_provider_core::DEFAULT_OPENAI_MODEL;
    let claude_default = jcode_provider_core::DEFAULT_CLAUDE_MODEL;
    let position = |prefix: &str, api_method: Option<&str>| {
        picker
            .entries
            .iter()
            .position(|model| {
                (model.name == prefix || model.name.starts_with(&format!("{prefix} (")))
                    && api_method.is_none_or(|method| {
                        model
                            .active_option()
                            .is_some_and(|route| route.api_method == method)
                    })
            })
            .unwrap_or_else(|| panic!("{prefix} {api_method:?} missing from {model_names:?}"))
    };

    let openai_rec = position(openai_default, Some("openai-oauth"));
    let claude_oauth = position(claude_default, Some("claude-oauth"));
    let claude_api = position(claude_default, Some("claude-api"));
    let stale_gpt = position("gpt-5.5", None);
    let stale_opus = position("claude-opus-4-8", None);
    let gpt54 = position("gpt-5.4", None);
    let codex = position("gpt-5.3-codex", None);

    assert!(
        openai_rec < claude_oauth,
        "OpenAI default should rank ahead of Claude default, got {model_names:?}"
    );
    for (index, label) in [
        (stale_gpt, "gpt-5.5"),
        (stale_opus, "claude-opus-4-8"),
        (gpt54, "gpt-5.4"),
        (codex, "gpt-5.3-codex"),
    ] {
        assert!(
            claude_oauth < index && claude_api < index,
            "current defaults should rank ahead of {label}, got {model_names:?}"
        );
        assert!(
            !picker.entries[index].recommended,
            "{label} is no longer a default and should not be recommended"
        );
    }
    for index in [openai_rec, claude_oauth, claude_api] {
        assert!(
            picker.entries[index].recommended,
            "{} should be recommended",
            picker.entries[index].name
        );
    }
    let recommended = picker
        .entries
        .iter()
        .filter(|entry| entry.recommended)
        .count();
    assert_eq!(
        recommended, 3,
        "only the default routes should be recommended, got {model_names:?}"
    );
}
