// Purpose: Exercise SSH catalog use, named profile levels and account-specific picker state.
// Invariants: Restore test configuration and surface provider refusal instead of claiming a saved effort.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/filter_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: crossterm [test]
// └── external: tempfile [test]
#[test]
fn ssh_model_picker_uses_wire_catalog_without_local_cache() {
    if crate::tui::app::commands_dispatch::ssh_test_runs_in_child(
        "ssh_model_picker_uses_wire_catalog_without_local_cache",
    ) {
        return;
    }
    assert!(super::model_picker_usage_path().is_none());
    assert!(super::model_picker_favorites_path().is_none());
    assert!(super::remote_model_catalog_cache_path().is_none());
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    app.remote_startup_phase = None;
    app.remote_provider_name = Some("remote-provider".to_string());
    app.remote_provider_model = Some("remote-test-model".to_string());
    app.remote_available_entries = vec!["remote-test-model".to_string()];
    assert!(!app.hydrate_remote_model_catalog_cache());
    let routes = app.build_remote_model_routes_fallback();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].model, "remote-test-model");
    assert_eq!(routes[0].api_method, "remote-catalog");
    app.open_model_picker();
    assert!(app.inline_interactive_state.is_some());
    assert!(app.pending_model_picker_load.is_none());
    app.persist_remote_model_catalog_cache();
    app.handle_inline_interactive_key(KeyCode::Char('o'), crossterm::event::KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("Saving a default model")
    );
    // Choosing a runtime route still stages a request for the remote daemon.
    for _ in 0..3 {
        if app.inline_interactive_state.is_some() {
            app.handle_inline_interactive_key(KeyCode::Enter, crossterm::event::KeyModifiers::NONE)
                .unwrap();
        }
    }
    assert!(app.pending_model_switch.is_some());
}

use super::{
    REMOTE_MODEL_CATALOG_CACHE_MAX_AGE_SECS, REMOTE_MODEL_CATALOG_CACHE_VERSION,
    REMOTE_MODEL_CATALOG_MAX_DETAIL_BYTES, RemoteModelCatalogCache,
    filter_routes_by_provider_allowlist, fold_model_picker_usage_efforts,
    key_char_eq_ignore_ascii_case, model_effort_step_preselection, model_picker_route_is_current,
    model_picker_route_is_default, model_picker_route_is_recommended,
    model_route_effort_levels_with_config, next_model_favorite_after_current,
    picker_is_runtime_model_picker, remote_model_catalog_cache_is_fresh,
    remote_model_catalog_cache_origin, remote_model_catalog_snapshot_is_safe,
    route_supports_reasoning_effort,
};
use crate::tui::{
    AgentModelTarget, App, InlineInteractiveState, PickerAction, PickerEntry, PickerKind,
    PickerOption,
};
use crossterm::event::KeyCode;

fn picker_entry(name: &str, provider: &str, usage_score: u32) -> PickerEntry {
    PickerEntry {
        name: name.to_string(),
        options: vec![picker_option(provider)],
        action: PickerAction::Model,
        selected_option: 0,
        is_current: false,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: usize::MAX,
        usage_score,
        old: false,
        created_date: None,
        effort: None,
    }
}

fn picker_option_with_method(provider: &str, api_method: &str) -> PickerOption {
    PickerOption {
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available: true,
        detail: String::new(),
        estimated_reference_cost_micros: None,
    }
}

fn picker_option(provider: &str) -> PickerOption {
    picker_option_with_method(provider, "test")
}

struct ConfigHomeGuard(Option<std::ffi::OsString>);

impl Drop for ConfigHomeGuard {
    fn drop(&mut self) {
        match self.0.take() {
            Some(home) => crate::env::set_var("JCODE_HOME", home),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        crate::config::Config::invalidate_cache();
    }
}

#[test]
fn named_profile_default_level_is_persisted_per_model() {
    let _env = crate::storage::lock_test_env();
    let _home = ConfigHomeGuard(jcode_env::var_os("JCODE_HOME"));
    let dir = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::config::Config::invalidate_cache();
    std::fs::write(dir.path().join("config.toml"),
        "[providers.custom]\ntype = \"openai-compatible\"\nbase_url = \"https://example.invalid/v1\"\n").unwrap();
    let mut app = crate::tui::app::tests::create_test_app();
    let mut entry = picker_entry("kimi-k3", "custom", 0);
    entry.options = vec![picker_option_with_method(
        "custom",
        "openai-compatible:custom",
    )];
    app.save_model_picker_default(0, &entry, Some("high"));
    crate::config::Config::invalidate_cache();
    let saved = crate::config::Config::load();
    let effort = saved.providers["custom"]
        .models
        .iter()
        .find(|model| model.id == "kimi-k3")
        .and_then(|model| model.reasoning_effort.as_deref());
    assert_eq!(effort, Some("high"));
    assert_eq!(
        super::saved_default_reasoning_effort("kimi-k3", &entry.options[0]).as_deref(),
        Some("high")
    );
}

#[test]
fn named_profile_effort_preserves_case_trim_fields_and_clear_semantics() {
    let _env = crate::storage::lock_test_env();
    let _home = ConfigHomeGuard(jcode_env::var_os("JCODE_HOME"));
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    std::fs::write(
        dir.path().join("config.toml"),
        r#"
[providers.Custom]
type = "openai-compatible"
base_url = "https://example.invalid/v1"
[[providers.Custom.models]]
id = " Kimi-K3 "
context_window = 123456
reasoning = true
reasoning_effort = "low"
"#,
    )
    .unwrap();
    crate::config::invalidate_config_cache();
    crate::config::Config::set_named_provider_model_reasoning_effort(
        "custom",
        " kimi-k3 ",
        Some("high"),
    )
    .unwrap();
    let loaded = crate::config::Config::load();
    assert_eq!(loaded.providers["Custom"].models.len(), 1);
    assert_eq!(
        loaded.providers["Custom"].models[0].context_window,
        Some(123456)
    );
    assert_eq!(loaded.providers["Custom"].models[0].reasoning, Some(true));
    assert_eq!(
        crate::provider::saved_default_reasoning_effort(
            &loaded,
            "KIMI-K3",
            "openai-compatible:CUSTOM",
            "custom"
        )
        .as_deref(),
        Some("high")
    );
    crate::config::Config::set_named_provider_model_reasoning_effort("CUSTOM", "kimi-k3", None)
        .unwrap();
    assert!(
        crate::config::Config::load().providers["Custom"].models[0]
            .reasoning_effort
            .is_none()
    );
    crate::config::Config::set_named_provider_model_reasoning_effort("custom", "unknown", None)
        .unwrap();
    assert_eq!(
        crate::config::Config::load().providers["Custom"]
            .models
            .len(),
        1
    );
    assert!(
        crate::config::Config::set_named_provider_model_reasoning_effort(
            "missing",
            "kimi-k3",
            Some("high")
        )
        .is_err()
    );
    assert!(
        crate::config::Config::set_named_provider_model_reasoning_effort(
            "custom",
            " ",
            Some("high")
        )
        .is_err()
    );
    std::fs::write(dir.path().join("config.toml"), "[broken").unwrap();
    assert!(
        crate::config::Config::set_named_provider_model_reasoning_effort(
            "custom",
            "kimi-k3",
            Some("high")
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("config.toml")).unwrap(),
        "[broken"
    );
}

#[test]
fn unsupported_default_effort_does_not_claim_saved_level() {
    let _env = crate::storage::lock_test_env();
    let _home = ConfigHomeGuard(jcode_env::var_os("JCODE_HOME"));
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::config::invalidate_config_cache();
    let mut app = crate::tui::app::tests::create_test_app();
    let mut entry = picker_entry("example-model", "unknown", 0);
    entry.options = vec![picker_option_with_method("unknown", "unknown")];
    app.save_model_picker_default(0, &entry, Some("high"));
    assert!(
        app.status_notice.as_ref().is_some_and(
            |(notice, _)| notice.starts_with("Default →") && !notice.contains("(high)")
        )
    );
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("(high)"))
    );
}

struct LevelRejectingProvider;

#[async_trait::async_trait]
impl crate::provider::Provider for LevelRejectingProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        unimplemented!("no inference in picker regression")
    }
    fn name(&self) -> &str {
        "custom"
    }
    fn model(&self) -> String {
        "deepseek-v4".into()
    }
    fn set_route_selection(
        &self,
        _selection: &crate::provider::RouteSelection,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn set_model(&self, _model: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn set_reasoning_effort(&self, effort: &str) -> anyhow::Result<()> {
        if effort == "high" {
            Ok(())
        } else {
            anyhow::bail!("unsupported effort {effort}")
        }
    }
    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(Self)
    }
}

#[test]
fn rejected_reasoning_level_is_reported_instead_of_claimed() {
    let _env = crate::storage::lock_test_env();
    let mut app = crate::tui::app::tests::create_test_app();
    app.provider = std::sync::Arc::new(LevelRejectingProvider);
    let mut entry = picker_entry("deepseek-v4", "custom", 0);
    entry.options = vec![picker_option_with_method(
        "custom",
        "openai-compatible:custom",
    )];
    app.apply_model_picker_choice(entry.clone(), Some("xhigh".into()));
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("`xhigh` was not applied")
    );
    assert!(
        app.status_notice
            .as_ref()
            .is_some_and(|(notice, _)| notice.contains("level unchanged"))
    );
    app.apply_model_picker_choice(entry, Some("high".into()));
    assert!(
        app.status_notice
            .as_ref()
            .is_some_and(|(notice, _)| !notice.contains("level unchanged"))
    );
}

#[test]
fn named_compatible_route_opens_reasoning_level_step_when_enabled() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(true),
            ..Default::default()
        },
    );
    let route = picker_option_with_method("custom", "openai-compatible:custom");
    assert_eq!(
        model_route_effort_levels_with_config("kimi-k3", &route, &config),
        vec!["none", "low", "medium", "high", "max"]
    );
}

#[test]
fn named_compatible_route_skips_level_step_when_disabled() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(false),
            ..Default::default()
        },
    );
    let route = picker_option_with_method("custom", "openai-compatible:custom");
    assert!(model_route_effort_levels_with_config("kimi-k3", &route, &config).is_empty());
}

#[test]
fn saved_account_model_picker_current_and_default_are_account_specific() {
    let work = picker_option_with_method("OpenAI", "openai-oauth@work");
    let personal = picker_option_with_method("OpenAI", "openai-oauth@personal");
    assert!(super::model_picker_route_is_current(
        "gpt-5.5",
        &work,
        "gpt-5.5",
        "OpenAI",
        Some("openai-oauth@work")
    ));
    assert!(!super::model_picker_route_is_current(
        "gpt-5.5",
        &personal,
        "gpt-5.5",
        "OpenAI",
        Some("openai-oauth@work")
    ));
    assert!(super::model_picker_route_is_default(
        "gpt-5.5",
        &work,
        Some("openai-oauth@work:gpt-5.5"),
        Some("openai-oauth")
    ));
    assert!(!super::model_picker_route_is_default(
        "gpt-5.5",
        &personal,
        Some("openai-oauth@work:gpt-5.5"),
        Some("openai-oauth")
    ));
    assert!(super::remote_catalog_api_method_is_safe(
        "openai-oauth@work",
        "OpenAI"
    ));
    assert!(super::remote_catalog_api_method_is_safe(
        "claude-oauth@personal",
        "Anthropic"
    ));
    assert!(!super::remote_catalog_api_method_is_safe(
        "claude-oauth@work:bad",
        "Anthropic"
    ));
    // #2543: Antigravity's official ACP transport is a known method only in
    // Antigravity's context.
    for method in ["acp", "cli", "https"] {
        assert!(super::remote_catalog_api_method_is_safe(
            method,
            "Antigravity"
        ));
    }
    assert!(!super::remote_catalog_api_method_is_safe("acp", "Unknown"));
}

fn model_route(model: &str, provider: &str, api_method: &str) -> crate::provider::ModelRoute {
    crate::provider::ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

#[path = "inline_interactive_model_options_tests.rs"]
mod model_options_tests;

#[path = "inline_interactive/catalog_tests.rs"]
mod catalog_tests;
#[path = "inline_interactive/filter_tests.rs"]
mod filter_tests;
#[path = "inline_interactive/route_tests.rs"]
mod route_tests;
