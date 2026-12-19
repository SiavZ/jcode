// Purpose: Check filtering, completion, favorite traversal and runtime picker scope.
// Invariants: Keep whole Unicode characters during completion and favor exact names over usage.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/filter_tests.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn model_picker_hotkey_char_matching_is_case_insensitive() {
    assert!(key_char_eq_ignore_ascii_case(KeyCode::Char('f'), 'f'));
    assert!(key_char_eq_ignore_ascii_case(KeyCode::Char('F'), 'f'));
    assert!(key_char_eq_ignore_ascii_case(KeyCode::Char('D'), 'd'));
    assert!(!key_char_eq_ignore_ascii_case(KeyCode::Char('x'), 'f'));
}

#[test]
fn runtime_model_picker_scope_excludes_agent_model_picker() {
    let runtime = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0],
        entries: vec![picker_entry("gpt-5.5", "OpenAI", 0)],
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };
    let mut agent_entry = picker_entry("Swarm / subagent", "gpt-5 default", 0);
    agent_entry.action = PickerAction::AgentTarget(AgentModelTarget::Swarm);
    let agent = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0],
        entries: vec![agent_entry],
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };

    assert!(picker_is_runtime_model_picker(&runtime));
    assert!(!picker_is_runtime_model_picker(&agent));
}

#[test]
fn favorite_cycle_reaches_every_favorite_across_fresh_picker_sorts() {
    // Favorites are model + route rows, with reasoning level chosen separately.
    let favorite_specs = [
        ("claude-opus-5", "Anthropic", 2550),
        ("claude-opus-4-8", "Anthropic", 950),
        ("claude-opus-4-8", "Bedrock", 0),
        ("claude-opus-4-8", "Copilot", 0),
    ];
    let mut current = ("claude-opus-5".to_string(), "Anthropic".to_string());
    let mut visited = Vec::new();
    for _ in 0..favorite_specs.len() {
        let mut entries: Vec<_> = favorite_specs
            .iter()
            .map(|(model, provider, usage_score)| {
                let mut entry = picker_entry(model, provider, *usage_score);
                entry.is_favorite = true;
                entry.is_current = (model.to_string(), provider.to_string()) == current;
                entry
            })
            .collect();
        entries.sort_by_key(|entry| {
            (
                !entry.is_current,
                std::cmp::Reverse(entry.usage_score),
                entry.name.clone(),
            )
        });
        let picker = InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entries.len()).collect(),
            entries,
            selected: 0,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        };
        let next = next_model_favorite_after_current(&picker)
            .expect("a favorited model should be selectable");
        let entry = &picker.entries[picker.filtered[next]];
        current = (
            entry.name.clone(),
            entry.active_option().unwrap().provider.clone(),
        );
        visited.push(format!("{} via {}", current.0, current.1));
    }
    assert_eq!(
        visited,
        [
            "claude-opus-4-8 via Anthropic",
            "claude-opus-4-8 via Bedrock",
            "claude-opus-4-8 via Copilot",
            "claude-opus-5 via Anthropic"
        ]
    );
}

#[test]
fn model_picker_tab_completes_only_whole_original_characters() {
    for (filter, names, expected) in [
        ("q", ["q東A", "q東B"], "q東"),
        ("東", ["東西A", "東西B"], "東西"),
        ("g", ["GPT-A", "gpt-B"], "GPT-"),
        ("q", ["qİXA", "qi\u{307}xB"], "qİX"),
        ("q", ["qİA", "qiB"], "q"),
        ("qİ", ["qİA", "qiB"], "qİ"),
    ] {
        let mut picker = InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: vec![0, 1],
            entries: names
                .iter()
                .map(|name| picker_entry(name, "OpenAI", 0))
                .collect(),
            selected: 0,
            column: 0,
            filter: filter.into(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        };
        App::tab_complete_inline_interactive_filter(&mut picker);
        assert_eq!(picker.filter, expected, "{names:?}");
    }
}

#[test]
fn model_picker_fuzzy_filter_prefers_previously_selected_route() {
    let mut picker = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0, 1],
        entries: vec![
            picker_entry("claude-opus-4.6", "Cursor", 0),
            picker_entry("claude-opus-4.5", "Anthropic", 150),
        ],
        selected: 0,
        column: 0,
        filter: "opus".to_string(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };

    App::apply_inline_interactive_filter(&mut picker);

    assert_eq!(picker.filtered, vec![1, 0]);
}

#[test]
fn model_picker_literal_multi_word_match_outranks_heavily_used_loose_match() {
    let mut picker = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0, 1, 2],
        entries: vec![
            picker_entry("gemini-2.5-pro", "OpenRouter", 5000),
            picker_entry("gpt-5.4", "OpenAI", 9000),
            picker_entry("gemini-3-neon", "Google", 0),
        ],
        selected: 0,
        column: 0,
        filter: "gemini neon".to_string(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };

    App::apply_inline_interactive_filter(&mut picker);

    assert_eq!(picker.filtered.first(), Some(&2));
}

#[test]
fn model_picker_fuzzy_filter_tolerates_common_typos() {
    let mut picker = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0, 1],
        entries: vec![
            picker_entry("gpt-5-codex", "OpenAI", 0),
            picker_entry("claude-opus-4.6", "Anthropic", 0),
        ],
        selected: 0,
        column: 0,
        filter: "codxe".to_string(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };

    App::apply_inline_interactive_filter(&mut picker);

    assert_eq!(picker.filtered, vec![0]);
}

#[test]
fn model_picker_exact_name_outranks_longer_frequently_used_prefix() {
    let mut picker = InlineInteractiveState {
        kind: PickerKind::Model,
        filtered: vec![0, 1],
        entries: vec![
            picker_entry("gpt-5.5", "OpenAI", 150),
            picker_entry("gpt-5", "OpenAI", 0),
        ],
        selected: 0,
        column: 0,
        filter: "gpt-5".to_string(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };

    App::apply_inline_interactive_filter(&mut picker);

    assert_eq!(picker.filtered, vec![1, 0]);
}
