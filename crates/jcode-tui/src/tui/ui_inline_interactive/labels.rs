// Purpose: Build display labels for models, routes, providers and warnings, and measure and pad them.
// Invariants: Widths are counted in terminal cells and unknown model ids are shown unchanged.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-provider-core/src/account_routing.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-tui/src/tui/app/helpers/model_names.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// └── external: unicode_width [runtime]
use unicode_width::UnicodeWidthStr;

pub(super) fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

pub(super) fn truncate_display(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let ch_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + ch_width + 1 > max_width {
            break;
        }
        out.push(ch);
        used += ch_width;
    }
    out.push('…');
    out
}

pub(super) fn pad_left_display(text: &str, width: usize) -> String {
    let truncated = truncate_display(text, width);
    let padding = width.saturating_sub(display_width(truncated.as_str()));
    format!("{}{}", truncated, " ".repeat(padding))
}

pub(super) fn api_method_display(raw: &str) -> String {
    crate::provider::ModelRouteApiMethod::parse(raw).display_label()
}

pub(super) fn route_method_display(route: &crate::tui::PickerOption) -> String {
    let method = api_method_display(&route.api_method);
    if jcode_provider_core::oauth_account_label(&route.api_method).is_none() {
        return method;
    }
    // Only the catalog identity prefix is authoritative, never later diagnostics.
    let email = route
        .detail
        .trim_start_matches("[global] ")
        .trim_start_matches("[session] ")
        .strip_prefix("account ")
        .and_then(|rest| rest.split(" · ").next());
    format!(
        "{method} · {}",
        crate::auth::account_store::masked_account_name(email)
    )
}

pub(super) fn route_provider_display(provider: &str, api_method: &str) -> String {
    if crate::provider::ModelRouteApiMethod::parse(api_method).is_openrouter()
        && provider != "auto"
        && !provider.contains("OpenRouter")
    {
        format!("OpenRouter/{}", provider)
    } else {
        provider.to_string()
    }
}

pub(super) fn picker_entry_display_name(entry: &crate::tui::PickerEntry) -> String {
    let base = picker_entry_pretty_name(entry);
    let default_marker = if entry.is_default { " default" } else { "" };
    let is_new = entry
        .options
        .iter()
        .any(|option| option.detail.contains("recently added"));
    let suffix = if is_new && !entry.is_current {
        format!(" new{}", default_marker)
    } else if entry.is_favorite {
        format!(" ♥{}", default_marker)
    } else if entry.recommended {
        format!(" ★{}", default_marker)
    } else if entry.old && !entry.is_current {
        if let Some(ref date) = entry.created_date {
            format!(" {}{}", date, default_marker)
        } else {
            format!(" old{}", default_marker)
        }
    } else if let Some(ref date) = entry.created_date {
        if !entry.is_current {
            format!(" {}{}", date, default_marker)
        } else {
            default_marker.to_string()
        }
    } else {
        default_marker.to_string()
    };

    format!("{}{}", base, suffix)
}

/// Human-friendly rendering of a model picker row's model name.
///
/// `/model` rows historically showed the raw provider model id
/// (`claude-opus-4-8`), which reads worse than the pretty names every other
/// surface uses (header, status line, info widgets). We prettify only the
/// well-known families so unfamiliar or namespaced ids (OpenRouter
/// `vendor/model`, local profiles) keep their exact spelling and stay
/// copy-pasteable.
pub(super) fn picker_entry_pretty_name(entry: &crate::tui::PickerEntry) -> String {
    if !matches!(
        entry.action,
        crate::tui::PickerAction::Model | crate::tui::PickerAction::AgentModelChoice { .. }
    ) {
        return entry.name.clone();
    }
    crate::tui::app::helpers::model_names::pretty_known_model_family(&entry.name)
        .unwrap_or_else(|| entry.name.clone())
}

pub(super) fn picker_row_marker(
    is_row_selected: bool,
    unavailable: bool,
    limited: bool,
) -> &'static str {
    if unavailable {
        "×"
    } else if limited {
        "⚠"
    } else if is_row_selected {
        "▸"
    } else {
        " "
    }
}

pub(super) fn route_detail_display_text(detail: &str, unavailable: bool) -> Option<String> {
    let trimmed = detail.trim();
    if unavailable {
        if trimmed.is_empty() {
            Some("unavailable".to_string())
        } else {
            Some(format!("unavailable · {}", trimmed))
        }
    } else if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(super) fn route_detail_is_limited(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("fallback:")
        || lower.contains("fallback model")
        || lower.contains("no tools")
        || lower.contains("requires an inference profile")
        || lower.contains("catalog still loading")
        || lower.contains("provider will initialize")
}

pub(super) fn selected_route_notice_text(
    picker: &crate::tui::InlineInteractiveState,
    route: Option<&crate::tui::PickerOption>,
) -> Option<(String, bool)> {
    if picker.kind != crate::tui::PickerKind::Model {
        return None;
    }
    let route = route?;
    let unavailable = !route.available;
    let detail = route_detail_display_text(&route.detail, unavailable)?;
    if unavailable {
        return Some((format!("× {}", detail), true));
    }
    if route_detail_is_limited(&route.detail) {
        return Some((format!("⚠ {}", detail), true));
    }
    if route
        .detail
        .to_ascii_lowercase()
        .contains("inference profile")
    {
        return Some((format!("ⓘ {}", detail), false));
    }
    None
}

pub(super) fn fuzzy_match_positions(pattern: &str, text: &str) -> Vec<usize> {
    jcode_fuzzy::fuzzy_match_token_positions(pattern, text)
}
