// Purpose: Resolve route-specific effort ladders, saved levels and preselection.
// Invariants: Use server metadata for remote decisions and preserve unrelated named profile settings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options_tests.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
use super::*;

/// Reasoning levels the route's runtime can apply to `model`, in ladder
/// order. Uses the route's own vocabulary: native OpenAI has a real `max`,
/// OpenRouter aliases it to `xhigh`, so model-id-only inference would
/// over-advertise. Swarm modes are orchestration rungs, not reasoning levels.
/// Empty means the route switches at once without a level step.
pub(in crate::tui::app) fn model_route_effort_levels(
    model: &str,
    route: &PickerOption,
) -> Vec<&'static str> {
    model_route_effort_levels_with_config(model, route, crate::config::config())
}

pub(super) fn model_route_effort_levels_with_config(
    model: &str,
    route: &PickerOption,
    config: &crate::config::Config,
) -> Vec<&'static str> {
    let defaults = crate::config::Config::default();
    let config = if crate::tui::is_ssh_remote() {
        &defaults
    } else {
        config
    };
    let metadata = (route.api_method == "chatgpt-web")
        .then(|| super::super::remote_chatgpt_web_metadata(model))
        .flatten();
    crate::provider::model_route_reasoning_efforts(
        model,
        &route.api_method,
        metadata.as_ref(),
        config,
    )
}

/// Short label for a reasoning level row.
pub(crate) fn reasoning_effort_picker_label(effort: &str) -> &str {
    match effort {
        "medium" => "med",
        other => other,
    }
}

/// The saved default reasoning effort for the provider family of `route`
/// (`anthropic_reasoning_effort` / `openai_reasoning_effort`), if any.
pub(super) fn named_model_default_effort(
    config: &crate::config::Config,
    key: &str,
    model: &str,
) -> Option<String> {
    let profile_id = key.strip_prefix("openai-compatible:").unwrap_or(key);
    let (_, profile) = config
        .providers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(profile_id))?;
    if profile.provider_type != crate::config::NamedProviderType::OpenAiCompatible {
        return None;
    }
    profile
        .models
        .iter()
        .find(|entry| entry.id.trim().eq_ignore_ascii_case(model.trim()))?
        .reasoning_effort
        .clone()
}

pub(super) fn persist_default_reasoning_effort(
    config: &crate::config::Config,
    key: Option<&str>,
    model: &str,
    effort: &str,
) -> Option<anyhow::Result<()>> {
    match key? {
        "claude-oauth" | "claude-api" => Some(
            crate::config::Config::set_anthropic_reasoning_effort(Some(effort)),
        ),
        "openai-oauth" | "openai-api" => Some(crate::config::Config::set_openai_reasoning_effort(
            Some(effort),
        )),
        key => {
            let profile_id = key.strip_prefix("openai-compatible:").unwrap_or(key);
            let (id, profile) = config
                .providers
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(profile_id))?;
            if profile.provider_type != crate::config::NamedProviderType::OpenAiCompatible {
                return None;
            }
            Some(
                crate::config::Config::set_named_provider_model_reasoning_effort(
                    id,
                    model,
                    Some(effort),
                ),
            )
        }
    }
}

pub(super) fn saved_default_reasoning_effort(model: &str, route: &PickerOption) -> Option<String> {
    // Provider defaults of an SSH-remote session are not the local config's.
    if crate::tui::is_ssh_remote() {
        return None;
    }
    let selection = crate::provider::MultiProvider::default_model_selection_from_route(
        model,
        &route.api_method,
        &route.provider,
    );
    let config = crate::config::config();
    match selection.provider_key.as_deref() {
        Some("claude-oauth") | Some("claude-api") => {
            config.provider.anthropic_reasoning_effort.clone()
        }
        Some("openai-oauth") | Some("openai-api") => {
            config.provider.openai_reasoning_effort.clone()
        }
        Some(key) => named_model_default_effort(config, key, model),
        None => None,
    }
}

/// Which level the step starts on: the session's effort when this is the
/// current model, else the saved default for the provider family, else
/// `high` (the recommended level), else the first level.
pub(super) fn model_effort_step_preselection(
    levels: &[&str],
    current_effort: Option<&str>,
    saved_effort: Option<&str>,
) -> usize {
    let find = |wanted: &str| levels.iter().position(|e| e.eq_ignore_ascii_case(wanted));
    current_effort
        .and_then(find)
        .or_else(|| saved_effort.and_then(find))
        .or_else(|| find("high"))
        .unwrap_or(0)
}
