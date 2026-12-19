// Purpose: Translate picker entries into runtime and saved model specs and summarize agent defaults.
// Invariants: Preserve provider, account and runtime identity across route serialization.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers/tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
use super::*;
use crate::tui::{AgentModelTarget, PickerEntry, PickerOption};

pub(super) fn slash_command_preview_filter(input: &str, commands: &[&str]) -> Option<String> {
    let trimmed = input.trim_start();
    for command in commands {
        if let Some(rest) = trimmed.strip_prefix(command) {
            if rest.is_empty() {
                return Some(String::new());
            }
            if rest
                .chars()
                .next()
                .map(|ch| ch.is_whitespace())
                .unwrap_or(false)
            {
                return Some(rest.trim_start().to_string());
            }
        }
    }
    None
}

pub(super) fn catchup_candidates(
    current_session_id: &str,
) -> Vec<crate::tui::session_picker::SessionInfo> {
    session_picker::load_sessions()
        .unwrap_or_default()
        .into_iter()
        .filter(|session| session.id != current_session_id && session.needs_catchup)
        .collect()
}

pub(super) fn catchup_queue_position(
    current_session_id: &str,
    session_id: &str,
) -> Option<(usize, usize)> {
    let candidates = catchup_candidates(current_session_id);
    let total = candidates.len();
    candidates
        .iter()
        .position(|session| session.id == session_id)
        .map(|idx| (idx + 1, total))
}

pub(super) fn agent_model_target_label(target: AgentModelTarget) -> &'static str {
    match target {
        AgentModelTarget::Swarm => "Swarm / subagent",
        AgentModelTarget::Review => "Code review",
        AgentModelTarget::Judge => "Judge",
        AgentModelTarget::Memory => "Memory extraction",
        AgentModelTarget::Ambient => "Ambient",
    }
}

pub(super) fn agent_model_target_slug(target: AgentModelTarget) -> &'static str {
    match target {
        AgentModelTarget::Swarm => "swarm",
        AgentModelTarget::Review => "review",
        AgentModelTarget::Judge => "judge",
        AgentModelTarget::Memory => "memory",
        AgentModelTarget::Ambient => "ambient",
    }
}

pub(super) fn agent_model_target_config_path(target: AgentModelTarget) -> &'static str {
    match target {
        AgentModelTarget::Swarm => "agents.swarm_model",
        AgentModelTarget::Review => "autoreview.model",
        AgentModelTarget::Judge => "autojudge.model",
        AgentModelTarget::Memory => "agents.memory_model",
        AgentModelTarget::Ambient => "ambient.model",
    }
}

pub(super) fn load_agent_model_override(target: AgentModelTarget) -> Option<String> {
    let cfg = crate::config::Config::load();
    match target {
        AgentModelTarget::Swarm => cfg.agents.swarm_model,
        AgentModelTarget::Review => cfg.autoreview.model,
        AgentModelTarget::Judge => cfg.autojudge.model,
        AgentModelTarget::Memory => cfg.agents.memory_model,
        AgentModelTarget::Ambient => cfg.ambient.model,
    }
}

pub(super) fn save_agent_model_override(
    target: AgentModelTarget,
    model: Option<&str>,
) -> anyhow::Result<()> {
    crate::config::Config::set_agent_model_default(agent_model_target_slug(target), model)
}

/// The model id of a model row. Rows no longer carry an effort suffix (the
/// level is picked in a second step), so the name is the id.
pub(super) fn model_entry_base_name(entry: &PickerEntry) -> String {
    entry.name.clone()
}

pub(super) fn openrouter_route_model_id(model: &str) -> String {
    crate::provider::openrouter_catalog_model_id(model).unwrap_or_else(|| model.to_string())
}

pub(super) fn model_picker_provider_hint_from_model_spec(model_spec: &str) -> Option<(&str, &str)> {
    let (provider_hint, bare_model) = model_spec.split_once(':')?;
    let provider_hint = provider_hint.trim();
    let bare_model = bare_model.trim();
    if provider_hint.is_empty() || bare_model.is_empty() {
        return None;
    }

    let normalized = provider_hint.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "claude"
            | "anthropic"
            | "openai"
            | "copilot"
            | "cursor"
            | "antigravity"
            | "bedrock"
            | "openrouter"
            | "gemini"
    ) || crate::provider_catalog::openai_compatible_profile_by_id(provider_hint).is_some()
    {
        Some((provider_hint, bare_model))
    } else {
        None
    }
}

pub(super) fn picker_route_model_spec(entry: &PickerEntry, route: &PickerOption) -> String {
    if jcode_provider_core::oauth_account_label(&route.api_method).is_some() {
        return picker_route_selection(entry, route).routed_model_spec();
    }
    let bare_name = model_entry_base_name(entry);
    let api_method = crate::provider::ModelRouteApiMethod::parse(&route.api_method);
    match api_method {
        crate::provider::ModelRouteApiMethod::Copilot => format!("copilot:{}", bare_name),
        crate::provider::ModelRouteApiMethod::GrokBuild => {
            crate::provider::grok_build_model_spec(&bare_name)
        }
        crate::provider::ModelRouteApiMethod::ClaudeCode { .. } => {
            crate::provider::claude_code_model_spec(&bare_name)
        }
        crate::provider::ModelRouteApiMethod::ClaudeOAuth => {
            format!("claude-oauth:{}", bare_name)
        }
        crate::provider::ModelRouteApiMethod::AnthropicApiKey if route.provider == "Anthropic" => {
            format!("claude-api:{}", bare_name)
        }
        crate::provider::ModelRouteApiMethod::Cursor => format!("cursor:{}", bare_name),
        crate::provider::ModelRouteApiMethod::Bedrock => format!("bedrock:{}", bare_name),
        crate::provider::ModelRouteApiMethod::OpenAIApiKey => format!("openai-api:{}", bare_name),
        crate::provider::ModelRouteApiMethod::OpenAIOAuth => {
            format!("openai-oauth:{}", bare_name)
        }
        _ if route.provider == "Antigravity" => format!("antigravity:{}", bare_name),
        crate::provider::ModelRouteApiMethod::OpenAiCompatible { .. } => {
            if let Some(profile_id) = openai_compatible_profile_id_for_route(route) {
                format!("{}:{}", profile_id, bare_name)
            } else {
                bare_name
            }
        }
        crate::provider::ModelRouteApiMethod::OpenRouter if route.provider != "auto" => format!(
            "{}@{}",
            openrouter_route_model_id(&bare_name),
            route.provider
        ),
        _ => bare_name,
    }
}

pub(super) fn picker_route_selection(
    entry: &PickerEntry,
    route: &PickerOption,
) -> crate::provider::RouteSelection {
    crate::provider::RouteSelection::from_model_route(&crate::provider::ModelRoute {
        catalog_metadata: None,
        model: model_entry_base_name(entry),
        provider: route.provider.clone(),
        api_method: route.api_method.clone(),
        available: route.available,
        detail: route.detail.clone(),
        usage: None,
        cheapness: None,
    })
}

pub(super) fn openai_compatible_profile_id_for_route(route: &PickerOption) -> Option<String> {
    match crate::provider::ModelRouteApiMethod::parse(&route.api_method) {
        crate::provider::ModelRouteApiMethod::OpenAiCompatible {
            profile_id: Some(profile_id),
        } => Some(profile_id),
        crate::provider::ModelRouteApiMethod::OpenAiCompatible { profile_id: None } => {
            crate::provider_catalog::openai_compatible_profile_id_for_display_name(&route.provider)
                .map(ToOwned::to_owned)
        }
        _ => None,
    }
}

pub(super) fn model_entry_saved_spec(entry: &PickerEntry) -> String {
    if entry.name == "inherit coordinator" {
        return "inherit".to_string();
    }
    let bare_name = model_entry_base_name(entry);
    let route = entry.options.get(entry.selected_option);
    if let Some(route) = route {
        picker_route_model_spec(entry, route)
    } else {
        bare_name
    }
}

pub(super) fn agent_model_inherit_fallback_label(target: AgentModelTarget) -> &'static str {
    match target {
        AgentModelTarget::Memory => "extraction auto-select",
        AgentModelTarget::Swarm
        | AgentModelTarget::Review
        | AgentModelTarget::Judge
        | AgentModelTarget::Ambient => "provider default",
    }
}

pub(super) fn normalize_agent_model_summary(
    target: AgentModelTarget,
    summary: Option<String>,
) -> String {
    let fallback = agent_model_inherit_fallback_label(target);
    let Some(summary) = summary.map(|value| value.trim().to_string()) else {
        return fallback.to_string();
    };
    if summary.is_empty() {
        return fallback.to_string();
    }

    match summary.to_ascii_lowercase().as_str() {
        "unknown" | "(unknown)" | "unknown model" => fallback.to_string(),
        "(provider default)" => "provider default".to_string(),
        "sidecar auto-select" | "(sidecar auto-select)" | "(extraction auto-select)" => {
            "extraction auto-select".to_string()
        }
        _ => summary,
    }
}

pub(super) fn agent_model_default_summary(target: AgentModelTarget, app: &App) -> String {
    if crate::tui::is_ssh_remote() {
        return "server default".into();
    }
    let summary = match target {
        AgentModelTarget::Swarm => load_agent_model_override(target)
            .or_else(|| app.session.subagent_model.clone())
            .or_else(|| Some(app.provider.model())),
        AgentModelTarget::Review => load_agent_model_override(target)
            .or_else(|| super::commands::preferred_one_shot_review_override().map(|(m, _)| m))
            .or_else(|| app.session.model.clone())
            .or_else(|| Some(app.provider.model())),
        AgentModelTarget::Judge => load_agent_model_override(target)
            .or_else(|| super::commands::preferred_one_shot_review_override().map(|(m, _)| m))
            .or_else(|| app.session.model.clone())
            .or_else(|| Some(app.provider.model())),
        AgentModelTarget::Memory => load_agent_model_override(target),
        AgentModelTarget::Ambient => load_agent_model_override(target),
    };

    normalize_agent_model_summary(target, summary)
}

#[cfg(test)]
mod tests;
