// Purpose: Exercise saved model specs, provider selection and agent role labels.
// Invariants: Retain exact account and effort information and keep Grok Build choices wire compatible.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/helpers/tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: serde_json [test]
use super::*;
use crate::tui::{PickerAction, PickerEntry, PickerOption};

#[test]
fn memory_model_picker_describes_extraction_not_recall() {
    let target = AgentModelTarget::Memory;
    assert_eq!(agent_model_target_label(target), "Memory extraction");
    assert_eq!(
        agent_model_target_config_path(target),
        "agents.memory_model"
    );
    assert_eq!(agent_model_target_slug(target), "memory");
    for summary in [
        None,
        Some(""),
        Some("unknown"),
        Some("(sidecar auto-select)"),
    ] {
        assert_eq!(
            normalize_agent_model_summary(target, summary.map(str::to_string)),
            "extraction auto-select"
        );
    }
}

fn entry(model: &str, route: PickerOption) -> PickerEntry {
    PickerEntry {
        name: model.to_string(),
        options: vec![route],
        action: PickerAction::Model,
        selected_option: 0,
        is_current: false,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: 0,
        usage_score: 0,
        old: false,
        created_date: None,
        effort: None,
    }
}

fn route(provider: &str, api_method: &str) -> PickerOption {
    PickerOption {
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available: true,
        detail: String::new(),
        estimated_reference_cost_micros: None,
    }
}

#[test]
fn saved_account_picker_specs_preserve_exact_account_and_effort() {
    for (provider, base, model) in [
        ("Anthropic", "claude-oauth", "claude-sonnet-4-6"),
        ("OpenAI", "openai-oauth", "gpt-5.5"),
    ] {
        for label in ["work", "personal", "research"] {
            let option = route(provider, &format!("{base}@{label}"));
            // Rows carry no effort suffix; the level is a second step.
            let mut entry = entry(model, option.clone());
            entry.effort = Some("high".into());
            let expected = format!("{base}@{label}:{model}");
            assert_eq!(picker_route_model_spec(&entry, &option), expected);
            assert_eq!(model_entry_saved_spec(&entry), expected);
            assert_eq!(
                picker_route_selection(&entry, &option).account_label(),
                Some(label)
            );
        }
    }
}

#[test]
fn model_picker_specs_preserve_provider_and_openai_auth_state_space() {
    for (model, route, expected) in [
        (
            "gpt-5.5",
            route("OpenAI", "openai-oauth"),
            "openai-oauth:gpt-5.5",
        ),
        (
            "gpt-5.5",
            route("OpenAI", "openai-api-key"),
            "openai-api:gpt-5.5",
        ),
        (
            "claude-opus-4-6",
            route("Anthropic", "claude-oauth"),
            "claude-oauth:claude-opus-4-6",
        ),
        (
            "claude-opus-4-6",
            route("Anthropic", "claude-api"),
            "claude-api:claude-opus-4-6",
        ),
        (
            "glm-51-nvfp4",
            route("Comtegra GPU Cloud", "openai-compatible:comtegra"),
            "comtegra:glm-51-nvfp4",
        ),
        (
            "claude-sonnet-4-6",
            route("Copilot", "copilot"),
            "copilot:claude-sonnet-4-6",
        ),
        (
            "grok-4.6",
            route("Grok Build", "grok-build-acp"),
            "grok-build:grok-4.6",
        ),
        (
            "grok-build:grok-4.6",
            route("Grok Build", "grok-build-acp"),
            "grok-build:grok-4.6",
        ),
    ] {
        let entry = entry(model, route.clone());
        assert_eq!(picker_route_model_spec(&entry, &route), expected);
    }
}

#[test]
fn model_picker_route_selection_preserves_runtime_key() {
    let route = route("NVIDIA NIM", "openai-compatible:nvidia-nim");
    let entry = entry("nvidia/example", route.clone());
    let selection = picker_route_selection(&entry, &route);
    assert_eq!(selection.model, "nvidia/example");
    assert_eq!(selection.provider_label, "NVIDIA NIM");
    assert_eq!(selection.api_method, "openai-compatible:nvidia-nim");
    assert_eq!(
        selection.runtime_key,
        crate::provider::RuntimeKey::OpenAiCompatible {
            profile_id: Some("nvidia-nim".to_string())
        }
    );
}

#[test]
fn model_picker_grok_build_route_selection_is_wire_safe() {
    let route = route("Grok Build", "grok-build-acp");
    let entry = entry("grok-build:grok-4.6", route.clone());
    let selection = picker_route_selection(&entry, &route);
    assert_eq!(
        selection.runtime_key,
        crate::provider::RuntimeKey::GrokBuild
    );
    assert_eq!(selection.routed_model_spec(), "grok-build:grok-4.6");
    serde_json::to_string(&selection).expect("Grok Build route selection must serialize");
}
