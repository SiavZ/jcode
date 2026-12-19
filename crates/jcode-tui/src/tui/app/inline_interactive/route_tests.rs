// Purpose: Verify provider-aware current, default and recommended rows and effort history migration.
// Invariants: Distinguish provider aliases from substring matches and preserve the selected API method.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
use super::*;

#[test]
fn model_picker_current_route_requires_matching_provider() {
    let openai_route = picker_option("OpenAI");
    let copilot_route = picker_option("Copilot");

    assert!(model_picker_route_is_current(
        "gpt-5.5",
        &openai_route,
        "gpt-5.5",
        "OpenAI",
        None,
    ));
    assert!(!model_picker_route_is_current(
        "gpt-5.5",
        &copilot_route,
        "gpt-5.5",
        "OpenAI",
        None,
    ));
}

#[test]
fn model_picker_current_route_requires_matching_api_method() {
    let oauth_route = picker_option_with_method("Anthropic", "claude-oauth");
    let api_key_route = picker_option_with_method("Anthropic", "claude-api");

    assert!(!model_picker_route_is_current(
        "claude-fable-5",
        &oauth_route,
        "claude-fable-5",
        "Claude",
        Some("claude-api"),
    ));
    assert!(model_picker_route_is_current(
        "claude-fable-5",
        &api_key_route,
        "claude-fable-5",
        "Claude",
        Some("claude-api"),
    ));
}

#[test]
fn model_picker_current_route_allows_provider_aliases() {
    assert!(jcode_provider_core::model_route_provider_labels_match(
        "Anthropic",
        "Claude"
    ));
    assert!(jcode_provider_core::model_route_provider_labels_match(
        "auto",
        "OpenRouter"
    ));
    assert!(jcode_provider_core::model_route_provider_labels_match(
        "GitHub Copilot",
        "Copilot"
    ));
    assert!(jcode_provider_core::model_route_provider_labels_match(
        "AWS Bedrock",
        "Bedrock"
    ));
}

#[test]
fn model_picker_provider_match_does_not_use_substring_false_positives() {
    assert!(!jcode_provider_core::model_route_provider_labels_match(
        "OpenRouter/OpenAI",
        "OpenAI"
    ));
    assert!(!jcode_provider_core::model_route_provider_labels_match(
        "OpenAI",
        "OpenRouter"
    ));
}

#[test]
fn model_picker_default_route_requires_matching_provider_when_config_has_provider() {
    let openai_route = picker_option_with_method("OpenAI", "openai-oauth");
    let copilot_route = picker_option_with_method("Copilot", "copilot");

    assert!(model_picker_route_is_default(
        "gpt-5.5",
        &openai_route,
        Some("gpt-5.5"),
        Some("openai"),
    ));
    assert!(!model_picker_route_is_default(
        "gpt-5.5",
        &copilot_route,
        Some("gpt-5.5"),
        Some("openai"),
    ));
}

#[test]
fn model_picker_default_route_marks_anthropic_api_config_provider() {
    // Regression: config `default_provider = "anthropic-api"` is the
    // dual-auth spelling of the route keyed `anthropic-api-key`. The picker
    // must still mark the Anthropic API-key route as the default ★ even
    // though the two spellings normalize differently, and must NOT mark the
    // OAuth route for the same model.
    let api_route = picker_option_with_method("Anthropic", "anthropic-api-key");
    let oauth_route = picker_option_with_method("Anthropic", "claude-oauth");

    assert!(model_picker_route_is_default(
        "claude-opus-4-8",
        &api_route,
        Some("claude-opus-4-8"),
        Some("anthropic-api"),
    ));
    assert!(!model_picker_route_is_default(
        "claude-opus-4-8",
        &oauth_route,
        Some("claude-opus-4-8"),
        Some("anthropic-api"),
    ));

    // The equivalent `claude-api` spelling behaves identically.
    assert!(model_picker_route_is_default(
        "claude-opus-4-8",
        &api_route,
        Some("claude-opus-4-8"),
        Some("claude-api"),
    ));
}

#[test]
fn model_effort_step_preselects_current_then_saved_then_high() {
    let levels = ["none", "low", "medium", "high", "xhigh", "max"];
    assert_eq!(
        model_effort_step_preselection(&levels, Some("low"), Some("max")),
        1
    );
    assert_eq!(
        model_effort_step_preselection(&levels, None, Some("max")),
        5
    );
    assert_eq!(model_effort_step_preselection(&levels, None, None), 3);
    assert_eq!(
        model_effort_step_preselection(&levels, Some("minimal"), Some("MAX")),
        5
    );
    assert_eq!(model_effort_step_preselection(&["low"], None, None), 0);
}

#[test]
fn model_picker_usage_folds_effort_keyed_history_into_model_rows() {
    let route = picker_option_with_method("OpenAI", "openai-oauth");
    let key = |effort: &str| format!("gpt-5.5\u{1f}OpenAI\u{1f}openai-oauth\u{1f}{effort}");
    let mut store = super::super::ModelPickerUsageStore::default();
    for (effort, count, secs) in [("high", 3, 10), ("low", 2, 30), ("", 1, 20)] {
        store.selections.insert(
            key(effort),
            super::super::ModelPickerUsageEntry {
                count,
                last_selected_unix_secs: secs,
            },
        );
    }
    fold_model_picker_usage_efforts(&mut store);
    assert_eq!(store.selections.len(), 1);
    let entry = &store.selections[&super::super::model_picker_usage_key("gpt-5.5", &route)];
    assert_eq!(entry.count, 6, "every level's picks count for the model");
    assert_eq!(entry.last_selected_unix_secs, 30);
    assert_eq!(
        super::super::model_picker_usage_score(&store, "gpt-5.5", &route),
        650
    );
}

#[test]
fn model_picker_default_route_honors_provider_prefixed_model_specs() {
    let openai_route = picker_option_with_method("OpenAI", "openai-oauth");
    let copilot_route = picker_option_with_method("Copilot", "copilot");

    assert!(model_picker_route_is_default(
        "gpt-5.5",
        &copilot_route,
        Some("copilot:gpt-5.5"),
        None,
    ));
    assert!(!model_picker_route_is_default(
        "gpt-5.5",
        &openai_route,
        Some("copilot:gpt-5.5"),
        None,
    ));
}

#[test]
fn model_picker_default_route_matches_openrouter_endpoint_specs() {
    let openrouter_openai_route = picker_option_with_method("OpenAI", "openrouter");

    assert!(model_picker_route_is_default(
        "gpt-5.5",
        &openrouter_openai_route,
        Some("openai/gpt-5.5@OpenAI"),
        Some("openrouter"),
    ));
    assert!(!model_picker_route_is_default(
        "gpt-5.5",
        &openrouter_openai_route,
        Some("anthropic/gpt-5.5@OpenAI"),
        Some("openrouter"),
    ));
}

#[test]
fn model_picker_recommended_route_is_provider_aware() {
    let openai_oauth_route = picker_option_with_method("OpenAI", "openai-oauth");
    let openai_api_key_route = picker_option_with_method("OpenAI", "openai-api-key");
    let copilot_route = picker_option_with_method("Copilot", "copilot");
    let claude_oauth_route = picker_option_with_method("Anthropic", "claude-oauth");
    let claude_openrouter_route = picker_option_with_method("Anthropic", "openrouter");
    let openrouter_auto_route = picker_option_with_method("auto", "openrouter");
    let openrouter_provider_route = picker_option_with_method("DeepSeek", "openrouter");
    let deepseek_direct_route = picker_option_with_method("DeepSeek", "openai-compatible:deepseek");
    let unavailable_openai_oauth_route = PickerOption {
        available: false,
        ..openai_oauth_route.clone()
    };

    assert!(model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_OPENAI_MODEL,
        &openai_oauth_route
    ));
    assert!(!model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_OPENAI_MODEL,
        &openai_api_key_route
    ));
    assert!(!model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_OPENAI_MODEL,
        &copilot_route
    ));
    assert!(!model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_OPENAI_MODEL,
        &unavailable_openai_oauth_route,
    ));

    // Recommendations follow the curated defaults (see jcode-provider-core):
    // the default Claude flagship is recommended; older Opus and
    // OpenRouter/Copilot routes are not.
    assert!(model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_CLAUDE_MODEL,
        &claude_oauth_route,
    ));
    assert!(!model_picker_route_is_recommended(
        "claude-opus-4-8",
        &claude_oauth_route,
    ));
    assert!(!model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_CLAUDE_MODEL,
        &claude_openrouter_route,
    ));
    assert!(!model_picker_route_is_recommended(
        jcode_provider_core::DEFAULT_CLAUDE_MODEL,
        &copilot_route,
    ));

    // DeepSeek routes are no longer in the recommended set at all.
    assert!(!model_picker_route_is_recommended(
        "deepseek/deepseek-v4-pro",
        &openrouter_auto_route,
    ));
    assert!(!model_picker_route_is_recommended(
        "deepseek/deepseek-v4-pro",
        &deepseek_direct_route,
    ));
    assert!(!model_picker_route_is_recommended(
        "deepseek/deepseek-v4-pro",
        &openrouter_provider_route,
    ));
}
