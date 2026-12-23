// Purpose: Parse provider filters, step scoped routes and rank matching entries.
// Invariants: Restore previous route choices between filters and keep agent pickers out of runtime scope parsing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/debug_picker_state.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/filter_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive/model_suggestions.rs
use super::*;

/// Split a model-picker filter into `@provider` scopes and free search text.
/// `@openrouter gpt` keeps OpenRouter routes and fuzzy-matches `gpt`. Only
/// whitespace-separated tokens that start with `@` are scopes, so the direct
/// `/model name@provider` syntax still searches as typed.
pub(crate) fn split_model_picker_filter(filter: &str) -> (Vec<String>, String) {
    let mut scopes = Vec::new();
    let mut search = Vec::new();
    for token in filter.split_whitespace() {
        match token.strip_prefix('@') {
            Some(scope) if !scope.is_empty() => {
                scopes.push(crate::provider::normalize_model_route_provider_label(scope))
            }
            Some(_) => {}
            None => search.push(token),
        }
    }
    (scopes, search.join(" "))
}

/// Provider a route is grouped under for `@provider` filtering and Ctrl+P
/// cycling. OpenRouter routes name their upstream (e.g. `Fireworks`), but the
/// user reaches them through OpenRouter.
pub(in crate::tui::app) fn model_route_provider_group(option: &crate::tui::PickerOption) -> String {
    // Azure preserves its own service identity while reusing this legacy transport.
    if crate::provider::ModelRouteApiMethod::parse(&option.api_method).is_openrouter()
        && crate::provider::normalize_model_route_provider_label(&option.provider) != "azureopenai"
    {
        "OpenRouter".to_string()
    } else {
        option.provider.clone()
    }
}

/// Whether a route belongs to every `@provider` scope. Scopes match the
/// provider group the route is reached through, so `@fireworks` never picks an
/// OpenRouter route that merely names Fireworks upstream (selecting it would
/// send the request through OpenRouter); `@openrouter` covers those routes.
pub(in crate::tui::app) fn model_route_matches_scopes(
    option: &crate::tui::PickerOption,
    scopes: &[String],
) -> bool {
    let group = model_route_provider_group(option);
    let profile = helpers::openai_compatible_profile_id_for_route(option)
        .map(|id| crate::provider::normalize_model_route_provider_label(&id));
    scopes.iter().all(|scope| {
        crate::provider::model_route_provider_labels_match(&group, scope)
            || (crate::provider::normalize_model_route_provider_label(&group) == "azureopenai"
                && scope == "azure")
            || profile.as_ref() == Some(scope)
    })
}

/// The `@provider` scopes currently narrowing a runtime model picker.
pub(in crate::tui::app) fn model_picker_scopes(picker: &InlineInteractiveState) -> Vec<String> {
    if picker_is_runtime_model_picker(picker) {
        split_model_picker_filter(&picker.filter).0
    } else {
        Vec::new()
    }
}

/// Next route of `entry` in `direction` (-1 or 1) that the scopes allow,
/// staying put at the ends. Keeps route-column navigation inside the filter
/// the header shows.
pub(in crate::tui::app) fn step_scoped_route(
    entry: &crate::tui::PickerEntry,
    scopes: &[String],
    forward: bool,
) -> usize {
    let allowed = |index: &usize| {
        scopes.is_empty() || model_route_matches_scopes(&entry.options[*index], scopes)
    };
    let current = entry.selected_option;
    let next = if forward {
        (current + 1..entry.options.len()).find(allowed)
    } else {
        (0..current).rev().find(allowed)
    };
    next.unwrap_or(current)
}

/// Enter on a model picker with no search text and no explicit row choice
/// opens the browser instead of switching to whatever model is listed first.
pub(in crate::tui::app) fn picker_enter_should_focus_model_browser(
    picker: &InlineInteractiveState,
) -> bool {
    let initial = model_picker_initial_selection(&picker.entries);
    picker_is_runtime_model_picker(picker)
        && picker.selected
            == picker
                .filtered
                .iter()
                .position(|&index| index == initial)
                .unwrap_or(0)
        && split_model_picker_filter(&picker.filter).1.is_empty()
}

/// Distinct provider groups in picker order, used by Ctrl+P.
pub(in crate::tui::app) fn model_picker_provider_groups(
    picker: &InlineInteractiveState,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut groups = Vec::new();
    for entry in &picker.entries {
        if !matches!(entry.action, PickerAction::Model) {
            continue;
        }
        for option in &entry.options {
            let group = model_route_provider_group(option);
            if seen.insert(crate::provider::normalize_model_route_provider_label(
                &group,
            )) {
                groups.push(group);
            }
        }
    }
    groups
}

/// `@scope` token for a provider group, e.g. `GitHub Copilot` -> `@githubcopilot`.
fn provider_scope_token(group: &str) -> String {
    format!(
        "@{}",
        crate::provider::normalize_model_route_provider_label(group)
    )
}

/// Ctrl+P / Ctrl+Shift+P: step the picker's provider scope through every
/// provider group, then back to all providers. Keeps the search text.
pub(in crate::tui::app) fn cycle_model_picker_provider(
    picker: &mut InlineInteractiveState,
    forward: bool,
) {
    let groups = model_picker_provider_groups(picker);
    if groups.is_empty() {
        return;
    }
    let (_, search) = split_model_picker_filter(&picker.filter);
    let current = model_picker_active_provider(picker).and_then(|active| {
        groups.iter().position(|group| {
            crate::provider::normalize_model_route_provider_label(group)
                == crate::provider::normalize_model_route_provider_label(&active)
        })
    });
    // Positions 0..len are providers, len is "all providers".
    let slots = groups.len() + 1;
    let at = current.unwrap_or(groups.len());
    let next = if forward {
        (at + 1) % slots
    } else {
        (at + slots - 1) % slots
    };
    picker.filter = match groups.get(next) {
        Some(group) if search.is_empty() => format!("{} ", provider_scope_token(group)),
        Some(group) => format!("{} {}", provider_scope_token(group), search),
        None => search,
    };
    picker.selected = 0;
    App::apply_inline_interactive_filter(picker);
}

/// Provider group named by the picker's single `@scope`, for display.
pub(crate) fn model_picker_active_provider(picker: &InlineInteractiveState) -> Option<String> {
    let (scopes, _) = split_model_picker_filter(&picker.filter);
    let [scope] = scopes.as_slice() else {
        return (!scopes.is_empty()).then(|| scopes.join(", "));
    };
    Some(
        picker
            .entries
            .iter()
            .flat_map(|entry| &entry.options)
            .find(|route| model_route_matches_scopes(route, &scopes))
            .map(model_route_provider_group)
            .unwrap_or_else(|| scope.clone()),
    )
}

impl App {
    pub(in crate::tui::app) fn picker_fuzzy_score(pattern: &str, text: &str) -> Option<i32> {
        jcode_fuzzy::fuzzy_score_tokens(pattern, text)
    }

    pub(in crate::tui::app) fn is_login_starter_entry(entry: &crate::tui::PickerEntry) -> bool {
        match entry.action {
            crate::tui::PickerAction::AutoApiKey
            | crate::tui::PickerAction::ExpandLoginProviders => true,
            crate::tui::PickerAction::Login(provider) => matches!(
                provider.target,
                crate::provider_catalog::LoginProviderTarget::OpenAi
                    | crate::provider_catalog::LoginProviderTarget::Claude
                    | crate::provider_catalog::LoginProviderTarget::Antigravity
                    | crate::provider_catalog::LoginProviderTarget::Gemini
                    | crate::provider_catalog::LoginProviderTarget::AutoImport
            ),
            crate::tui::PickerAction::Account(_) => false,
            _ => true,
        }
    }

    pub(in crate::tui::app) fn apply_inline_interactive_filter(
        picker: &mut InlineInteractiveState,
    ) {
        // Runtime model pickers accept `@provider` scopes next to the search
        // text. Scope each entry to its first matching route so the row shows
        // (and Enter selects) that provider's route.
        let (scopes, search) = if picker_is_runtime_model_picker(picker) {
            split_model_picker_filter(&picker.filter)
        } else {
            (Vec::new(), picker.filter.clone())
        };
        // Put back routes an earlier scope switched, so each pass starts from
        // the user's own route choices. Entries still in scope are switched
        // again below; the rest keep the route the user had before.
        for (index, original) in std::mem::take(&mut picker.scoped_route_restore) {
            if let Some(entry) = picker.entries.get_mut(index)
                && original < entry.options.len()
            {
                entry.selected_option = original;
            }
        }
        let mut scoped: Option<Vec<usize>> = None;
        if !scopes.is_empty() {
            let mut keep = Vec::new();
            for (index, entry) in picker.entries.iter_mut().enumerate() {
                if let Some(option_index) = entry
                    .options
                    .iter()
                    .position(|option| model_route_matches_scopes(option, &scopes))
                {
                    if !entry
                        .active_option()
                        .is_some_and(|option| model_route_matches_scopes(option, &scopes))
                    {
                        picker
                            .scoped_route_restore
                            .push((index, entry.selected_option));
                        entry.selected_option = option_index;
                    }
                    keep.push(index);
                }
            }
            scoped = Some(keep);
        }
        let candidates: Vec<usize> = scoped.unwrap_or_else(|| (0..picker.entries.len()).collect());
        if search.trim().is_empty() {
            let collapsed_login = picker.kind == crate::tui::PickerKind::Login
                && picker.entries.iter().any(|entry| {
                    matches!(entry.action, crate::tui::PickerAction::ExpandLoginProviders)
                });
            if collapsed_login {
                picker.filtered = picker
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, entry)| Self::is_login_starter_entry(entry).then_some(i))
                    .collect();
            } else {
                picker.filtered = candidates;
            }
        } else {
            let query = search.trim();
            let runtime_model = picker_is_runtime_model_picker(picker);
            // Prepare the query once per keystroke instead of re-parsing and
            // re-lowercasing it for every entry.
            let prepared = jcode_fuzzy::PreparedTokenQuery::new(&search);
            let query_words: Vec<String> =
                query.split_whitespace().map(|w| w.to_lowercase()).collect();
            let mut scored: Vec<(usize, (bool, bool, i32))> = candidates
                .into_iter()
                .filter_map(|i| {
                    let m = &picker.entries[i];
                    if matches!(m.action, crate::tui::PickerAction::ExpandLoginProviders) {
                        return None;
                    }
                    let score = prepared.score(&picker.filter_text(m))?;
                    let exact = m.name.eq_ignore_ascii_case(query);
                    let name_lower = m.name.to_lowercase();
                    let literal = query_words.iter().all(|w| name_lower.contains(w.as_str()));
                    if runtime_model {
                        return Some((i, (exact, literal, score)));
                    }
                    // Usage and recommendation only nudge ranking. They
                    // must never outweigh match quality, otherwise a
                    // frequently used model that loosely matches the
                    // query buries the model the user is typing.
                    let bonus = (m.usage_score / 10).min(30) as i32
                        + if literal { 80 } else { 0 }
                        + if m.recommended { 5 } else { 0 };
                    Some((i, (exact, false, score.saturating_add(bonus))))
                })
                .collect();
            if runtime_model {
                // /model rows are already release-ranked; the stable sort keeps
                // that order for equal-quality matches (upstream f6f30d6841).
                scored.sort_by_key(|&(_, quality)| std::cmp::Reverse(quality));
            } else {
                scored.sort_by(|a, b| {
                    let (left, right) = (&picker.entries[a.0], &picker.entries[b.0]);
                    b.1.cmp(&a.1)
                        .then_with(|| left.recommendation_rank.cmp(&right.recommendation_rank))
                        .then_with(|| left.name.cmp(&right.name))
                });
            }
            picker.filtered = scored.into_iter().map(|(i, _)| i).collect();
        }
        if picker.filtered.is_empty() {
            picker.selected = 0;
        } else {
            picker.selected = picker.selected.min(picker.filtered.len() - 1);
        }
    }

    pub(in crate::tui::app) fn tab_complete_inline_interactive_filter(
        picker: &mut InlineInteractiveState,
    ) {
        if picker.filtered.is_empty() {
            return;
        }
        if picker.filtered.len() == 1 {
            let name = picker.entries[picker.filtered[0]].name.clone();
            picker.filter = name;
            Self::apply_inline_interactive_filter(picker);
            return;
        }
        let original = &picker.entries[picker.filtered[0]].name;
        let first = original.to_lowercase();
        let mut common = first.chars().count();
        for &i in &picker.filtered[1..] {
            let other = picker.entries[i].name.to_lowercase();
            common = first
                .chars()
                .take(common)
                .zip(other.chars())
                .take_while(|(a, b)| a == b)
                .count();
        }

        // A lowercase match may end inside an expansion such as İ → i + ◌̇.
        let mut folded = 0;
        let mut end = 0;
        for ch in original.chars() {
            let next = folded + ch.to_lowercase().count();
            if next > common {
                break;
            }
            folded = next;
            end += ch.len_utf8();
        }
        if folded > picker.filter.to_lowercase().chars().count() {
            picker.filter = original[..end].to_string();
            Self::apply_inline_interactive_filter(picker);
        }
    }
}
