// Purpose: Turn provider, account, context, cost, git and directory data into short status labels.
// Invariants: Unknown and placeholder values are left out instead of being shown as facts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/session_facts.rs
// └── external: ratatui [runtime]
use crate::tui::color_support::rgb;
use crate::tui::session_facts;
use ratatui::prelude::*;

/// Git facts for the status line. Cloud sessions keep their repository in
/// `dual_git_info.cloud`, so prefer that over the (absent) local `git_info`.
pub(super) fn overscroll_git_info(
    data: &crate::tui::info_widget::InfoWidgetData,
) -> Option<&crate::tui::info_widget::GitInfo> {
    if let Some(dual) = &data.dual_git_info
        && let crate::tui::cloud_git::RepoState::Ready(info) = &dual.cloud
    {
        return Some(info);
    }
    data.git_info.as_ref()
}

/// Compact git branch label for the status line and fact stack. Truncated so
/// long branch names cannot crowd out the other facts.
pub(super) fn overscroll_git_branch(
    data: &crate::tui::info_widget::InfoWidgetData,
) -> Option<String> {
    let branch = overscroll_git_info(data)?.branch.trim();
    if branch.is_empty() {
        return None;
    }
    let mut label: String = branch.chars().take(24).collect();
    if branch.chars().count() > 24 {
        label.push('…');
    }
    Some(label)
}

/// Git status counts using the git widget palette. Level 0 is the full
/// `~modified +staged ?untracked ↑ahead ↓behind` form, level 1 collapses the
/// local changes into a single `±N` count, and level 2 hides it. `None` when
/// the tree is clean and in sync.
pub(super) fn overscroll_git_status_spans(
    info: &crate::tui::info_widget::GitInfo,
    level: u8,
) -> Option<Vec<Span<'static>>> {
    let parts: Vec<(usize, &str, Color)> = match level {
        0 => vec![
            (info.modified, "~", rgb(240, 200, 80)),
            (info.staged, "+", rgb(100, 200, 100)),
            (info.untracked, "?", rgb(140, 140, 150)),
            (info.ahead, "↑", rgb(100, 200, 100)),
            (info.behind, "↓", rgb(255, 140, 100)),
        ],
        1 => vec![
            (
                info.modified + info.staged + info.untracked,
                "±",
                rgb(240, 200, 80),
            ),
            (info.ahead, "↑", rgb(100, 200, 100)),
            (info.behind, "↓", rgb(255, 140, 100)),
        ],
        _ => return None,
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (count, symbol, color) in parts {
        if count == 0 {
            continue;
        }
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("{symbol}{count}"),
            Style::default().fg(color),
        ));
    }
    (!spans.is_empty()).then_some(spans)
}

fn overscroll_dir_label(path: &str) -> Option<String> {
    session_facts::dir_label_short(path)
}

pub(super) fn overscroll_directory_transition(
    original: Option<&str>,
    current: Option<&str>,
) -> Option<String> {
    let current = current.filter(|path| !path.trim().is_empty())?;
    let label = overscroll_dir_label(current).unwrap_or_else(|| current.to_string());
    let Some(original) = original.filter(|path| !path.trim().is_empty()) else {
        return Some(label);
    };
    if std::path::Path::new(original) == std::path::Path::new(current) {
        return Some(label);
    }
    let origin_label = overscroll_dir_label(original).unwrap_or_else(|| original.to_string());
    // Elision can hide the differing ancestor. Keep both paths distinguishable.
    if origin_label == label {
        Some(format!("{original} → {current}"))
    } else {
        Some(format!("{origin_label} → {label}"))
    }
}

/// Placeholder header strings used during remote startup; not real model names.
pub(super) fn overscroll_is_placeholder(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("connecting")
        || m.starts_with("loading")
        || m == "connected"
        || m.contains("connecting to server")
}

/// Inert runtime provider labels (remote/replay/test-harness) shown before the
/// real provider name is known; not real provider names.
fn overscroll_is_runtime_placeholder(provider: &str) -> bool {
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "remote" | "serverless" | "replay" | "test-harness"
    )
}

pub(super) fn overscroll_provider(provider: &str, model: &str) -> Option<String> {
    let provider = if provider.eq_ignore_ascii_case("serverless") {
        crate::provider::provider_for_model(model)?
    } else {
        provider.trim()
    };
    (!provider.is_empty() && !overscroll_is_runtime_placeholder(provider))
        .then(|| overscroll_provider_display(provider))
}

pub(super) fn overscroll_provider_display(provider: &str) -> String {
    match provider.to_ascii_lowercase().as_str() {
        // Keep provider labels credential-neutral: the adjacent auth chip
        // (`overscroll_auth_label`) reports OAuth vs API key from the canonical
        // credential resolution. Baking a credential into the provider name
        // used to produce contradictions like "Claude OAuth · API key" when
        // the Anthropic route was pinned to the API key.
        "claude" => "Claude".to_string(),
        "anthropic" => "Anthropic".to_string(),
        "openai" => "OpenAI".to_string(),
        "openrouter" => "OpenRouter".to_string(),
        "opencode" => "OpenCode".to_string(),
        "gemini" => "Gemini".to_string(),
        "copilot" => "GitHub Copilot".to_string(),
        "cursor" => "Cursor".to_string(),
        "bedrock" => "AWS Bedrock".to_string(),
        "antigravity" => "Antigravity".to_string(),
        _ => provider.to_string(),
    }
}

pub(super) fn overscroll_serving_auth(
    method: jcode_provider_core::ServingAuth,
) -> (&'static str, Color) {
    use jcode_provider_core::ServingAuth;
    let neutral = rgb(180, 180, 190);
    match method {
        ServingAuth::Oauth => ("OAuth", rgb(100, 200, 180)),
        ServingAuth::ApiKey => ("API key", neutral),
        ServingAuth::NoAuth => ("No auth", neutral),
        ServingAuth::Subscription => ("Subscription", neutral),
        ServingAuth::EntraId => ("Entra ID", neutral),
        ServingAuth::Oidc => ("OIDC", neutral),
        ServingAuth::AwsSdk => ("AWS SDK", neutral),
        ServingAuth::Unknown => ("Auth unknown", neutral),
    }
}

pub(super) fn overscroll_auth_label(
    method: crate::tui::info_widget::AuthMethod,
) -> Option<(&'static str, Color)> {
    use crate::tui::info_widget::AuthMethod;
    match method {
        AuthMethod::Unknown => None,
        AuthMethod::ApiKey | AuthMethod::AnthropicApiKey | AuthMethod::OpenAIApiKey => {
            Some(("API key", rgb(180, 180, 190)))
        }
        AuthMethod::OpenRouterApiKey | AuthMethod::OpenCodeApiKey => {
            Some(("API key", rgb(140, 180, 255)))
        }
        AuthMethod::AnthropicOAuth => Some(("OAuth", rgb(255, 160, 100))),
        AuthMethod::OpenAIOAuth => Some(("OAuth", rgb(100, 200, 180))),
        AuthMethod::CopilotOAuth => Some(("OAuth", rgb(110, 200, 140))),
        AuthMethod::GeminiOAuth => Some(("OAuth", rgb(120, 190, 255))),
    }
}

pub(super) fn overscroll_short_reasoning(effort: &str) -> Option<&str> {
    let effort = effort.trim();
    if effort.is_empty() {
        return None;
    }
    Some(match effort {
        "swarm" => crate::tui::app::effort_display_label(effort),
        "max" => "max",
        "xhigh" => "xhigh",
        "high" => "high",
        "medium" => "medium",
        "low" => "low",
        "none" => "none",
        other => other,
    })
}

pub(super) fn overscroll_context_usage(
    data: &crate::tui::info_widget::InfoWidgetData,
) -> Option<(usize, usize)> {
    let used_tokens = if let Some(observed) = data.observed_context_tokens {
        observed as usize
    } else {
        let info = data.context_info.as_ref()?;
        if info.total_chars == 0 {
            return None;
        }
        info.estimated_tokens()
    };
    let limit = data
        .context_limit
        .unwrap_or(crate::provider::DEFAULT_CONTEXT_LIMIT)
        .max(1);
    Some((used_tokens, limit))
}

pub(super) fn overscroll_cost(data: &crate::tui::info_widget::InfoWidgetData) -> Option<String> {
    let info = data.visible_usage()?;
    if info.provider != crate::tui::info_widget::UsageProvider::CostBased {
        return None;
    }
    if let Some(note) = info.token_caveat() {
        return Some(note.to_owned());
    }
    // Even a complete token report is valued at estimated API rates. The
    // extra tilde distinguishes a live preview including unreported output.
    let live = if info.estimated_output_cost > 0.0 {
        "~"
    } else {
        ""
    };
    let total = info.total_cost + info.estimated_output_cost;
    if total > 0.0 && total < 0.0001 {
        Some(format!("{live}<$0.0001 est."))
    } else {
        Some(format!("{live}${total:.4} est."))
    }
}

/// The tightest subscription window determines the remaining account allowance.
/// Never turn missing usage or an API-key cost total into a fictional quota.
pub(super) fn overscroll_account_remaining(
    data: &crate::tui::info_widget::InfoWidgetData,
) -> Option<u8> {
    use crate::tui::info_widget::{AuthMethod, UsageProvider};
    let info = data.usage_info.as_ref()?;
    if !matches!(
        (data.auth_method, info.provider),
        (AuthMethod::OpenAIOAuth, UsageProvider::OpenAI)
            | (AuthMethod::AnthropicOAuth, UsageProvider::Anthropic)
    ) {
        return None;
    }
    if info.limit_reached {
        return Some(0);
    }
    if !info.available
        || !info.five_hour.is_finite()
        || !info.seven_day.is_finite()
        || info.spark.is_some_and(|value| !value.is_finite())
    {
        return None;
    }
    Some(100u8.saturating_sub(info.max_usage_pct()))
}

/// Format context counts compactly while retaining useful precision.
pub(super) fn overscroll_format_tokens(tokens: usize) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 10_000 {
        format!("{}k", tokens / 1000)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1000.0)
    } else {
        tokens.to_string()
    }
}

/// Render the colored percentage alongside the context token counts.
pub(super) fn overscroll_context_percentage(used: usize, limit: usize) -> Span<'static> {
    let limit = limit.max(1);
    let ratio = (used as f64 / limit as f64).clamp(0.0, 1.0);
    let pct = (ratio * 100.0).round() as u16;

    // Match the info widget usage bar palette (based on remaining context).
    let left_pct = 100u16.saturating_sub(pct);
    let fill_color = if left_pct <= 20 {
        rgb(255, 100, 100)
    } else if left_pct <= 50 {
        rgb(255, 200, 100)
    } else {
        rgb(100, 200, 100)
    };
    Span::styled(format!("{}%", pct), Style::default().fg(fill_color).bold())
}
