// Purpose: Check picker widths, account rows, column alignment and route notices.
// Invariants: Share sample pickers with the label and hint tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive_tests/hints.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive_tests/labels.rs
#[path = "ui_inline_interactive_tests/hints.rs"]
mod hints_tests;
#[path = "ui_inline_interactive_tests/labels.rs"]
mod labels_tests;

use super::*;

#[test]
fn account_priority_titles_and_normalized_colors_are_width_safe() {
    let mut picker = sample_account_picker(false);
    let entry = &mut picker.entries[0];
    entry.recommendation_rank = 0;
    entry.name = "界界 very.long.account@example.com · Pro".into();
    let (title, prefix) = account_picker_entry_title(entry, false);
    assert!(!title.starts_with("P1"));
    assert_eq!(prefix, 0);
    entry.recommendation_rank = u32::MAX as usize;
    assert_eq!(account_picker_entry_title(entry, false).0, title);
    for available in [0, 1, 4, 8, 12, 16, 24, 40, 80, 160] {
        assert!(picker_render_width(&picker, available) <= available);
        assert!(display_width(&pad_left_display(&title, available)) <= available);
    }
    let base = Color::Rgb(200, 200, 220);
    let bright = account_priority_color(base, 40, [40, 50, 90].into_iter());
    let middle = account_priority_color(base, 50, [40, 50, 90].into_iter());
    let dim = account_priority_color(base, 90, [40, 50, 90].into_iter());
    assert_eq!(bright, base);
    assert_eq!(middle, Color::Rgb(160, 160, 176));
    assert_eq!(dim, Color::Rgb(120, 120, 132));
    let indexed = Color::Indexed(239);
    assert_eq!(
        account_priority_color(indexed, 0, [0, 1].into_iter()),
        indexed
    );
    assert_ne!(
        account_priority_color(indexed, 1, [0, 1].into_iter()),
        indexed
    );
    assert_ne!(bright, middle);
    assert_ne!(middle, dim);
    assert_eq!(
        bright,
        account_priority_color(base, 0, [0, 1, 2].into_iter())
    );
    assert_eq!(
        bright,
        account_priority_color(base, 90, [90, 90].into_iter())
    );
    assert!(model_picker_top_hint(&picker).unwrap().contains("Ctrl+D"));
}

#[test]
fn format_elapsed_uses_whole_seconds_below_one_minute() {
    assert_eq!(format_elapsed(0.0), "0s");
    assert_eq!(format_elapsed(1.2), "1s");
    assert_eq!(format_elapsed(59.9), "59s");
    assert_eq!(format_elapsed(61.2), "1m 1s");
}

#[test]
fn selected_fallback_model_shows_warning_notice() {
    let mut picker = sample_picker();
    picker.entries[0].options[0].detail =
        "https://mkp-api.fptcloud.com; fallback: static provider model list".to_string();

    let (notice, warning) = selected_route_notice_text(&picker, picker.entries[0].active_option())
        .expect("fallback model should show a warning notice");

    assert!(warning);
    assert!(notice.starts_with("⚠ "));
    assert!(notice.contains("fallback: static provider model list"));
}

fn sample_picker() -> crate::tui::InlineInteractiveState {
    crate::tui::InlineInteractiveState {
        kind: crate::tui::PickerKind::Model,
        filtered: vec![0],
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
        entries: vec![crate::tui::PickerEntry {
            name: "gpt-5.4".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "openai".to_string(),
                api_method: "oauth".to_string(),
                available: true,
                detail: String::new(),
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Model,
            selected_option: 0,
            is_current: true,
            is_default: false,
            is_favorite: false,
            recommended: true,
            recommendation_rank: 0,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: None,
        }],
    }
}

#[test]
fn model_suggestions_align_provider_and_method_columns() {
    let mut picker = sample_picker();
    picker.entries[0].is_default = true;
    let mut other = picker.entries[0].clone();
    other.name = "模型 (minimal)".into();
    other.is_current = false;
    other.is_default = false;
    other.recommended = false;
    other.created_date = Some("Sep 2026".into());
    other.options[0].provider = "Anthropic".into();
    other.options[0].api_method = "openai-api-key".into();
    picker.entries.push(other);
    picker.filtered.push(1);
    for preview in [false, true] {
        picker.preview = preview;
        let lines = model_suggestion_lines(&picker, 4);
        let texts: Vec<String> = lines
            .iter()
            .skip(usize::from(!preview))
            .take(2)
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        let column =
            |row: usize, label: &str| display_width(&texts[row][..texts[row].find(label).unwrap()]);
        assert_eq!(column(0, "openai"), column(1, "Anthropic"));
        assert_eq!(column(0, "oauth"), column(1, "api key"));
        assert!(texts[0].contains("default current"));
        assert!(texts[1].contains("Sep 2026"));
    }
}

#[test]
fn model_suggestions_measure_only_visible_filtered_rows() {
    let mut picker = sample_picker();
    let mut hidden = picker.entries[0].clone();
    hidden.name = "x".repeat(200);
    hidden.options[0].provider = "y".repeat(200);
    picker.entries.push(hidden);
    let baseline = model_suggestion_lines(&picker, 1);
    picker.filtered.push(1);
    let lines = model_suggestion_lines(&picker, 1);
    // The only difference is the remaining-results indicator.
    assert_eq!(
        lines[0].spans[..lines[0].spans.len() - 1],
        baseline[0].spans
    );
    picker.filtered = vec![1, 0];
    picker.selected = 1;
    let scrolled = model_suggestion_lines(&picker, 1);
    assert_eq!(
        scrolled[0].spans[..scrolled[0].spans.len() - 1],
        baseline[0].spans
    );
    assert!(model_suggestion_lines(&picker, 0).is_empty());
}

fn sample_account_picker(mixed_providers: bool) -> crate::tui::InlineInteractiveState {
    let mut models = vec![crate::tui::PickerEntry {
        name: "work".to_string(),
        options: vec![crate::tui::PickerOption {
            provider: "Claude".to_string(),
            api_method: "active".to_string(),
            available: true,
            detail: String::new(),
            estimated_reference_cost_micros: None,
        }],
        action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
            provider_id: "claude".to_string(),
            label: "work".to_string(),
        }),
        selected_option: 0,
        is_current: true,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: usize::MAX,
        usage_score: 0,
        old: false,
        created_date: None,
        effort: None,
    }];

    if mixed_providers {
        models.push(crate::tui::PickerEntry {
            name: "personal".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "OpenAI".to_string(),
                api_method: "saved".to_string(),
                available: true,
                detail: String::new(),
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
                provider_id: "openai".to_string(),
                label: "personal".to_string(),
            }),
            selected_option: 0,
            is_current: false,
            is_default: false,
            is_favorite: false,
            recommended: false,
            recommendation_rank: usize::MAX,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: None,
        });
    }

    crate::tui::InlineInteractiveState {
        kind: crate::tui::PickerKind::Account,
        filtered: (0..models.len()).collect(),
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
        entries: models,
    }
}

fn sample_agent_target_picker() -> crate::tui::InlineInteractiveState {
    crate::tui::InlineInteractiveState {
        kind: crate::tui::PickerKind::Model,
        filtered: vec![0],
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
        entries: vec![crate::tui::PickerEntry {
            name: "Swarm / subagent".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "gpt-5 default".to_string(),
                api_method: "agents.swarm_model".to_string(),
                available: true,
                detail: "/agents swarm".to_string(),
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::AgentTarget(crate::tui::AgentModelTarget::Swarm),
            selected_option: 0,
            is_current: false,
            is_default: false,
            is_favorite: false,
            recommended: false,
            recommendation_rank: usize::MAX,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: None,
        }],
    }
}

#[test]
fn selected_model_route_notice_explains_unavailable_and_limited_routes() {
    let mut picker = sample_picker();
    picker.entries[0].options[0].available = false;
    picker.entries[0].options[0].detail = "legacy Bedrock model".to_string();
    let notice = selected_route_notice_text(&picker, picker.entries[0].active_option());
    assert_eq!(
        notice
            .as_ref()
            .map(|(text, warning)| (text.as_str(), *warning)),
        Some(("× unavailable · legacy Bedrock model", true))
    );

    picker.entries[0].options[0].available = true;
    picker.entries[0].options[0].detail = "ConverseStream · no tools".to_string();
    let notice = selected_route_notice_text(&picker, picker.entries[0].active_option());
    assert_eq!(
        notice
            .as_ref()
            .map(|(text, warning)| (text.as_str(), *warning)),
        Some(("⚠ ConverseStream · no tools", true))
    );
}

#[test]
fn picker_render_width_uses_intrinsic_content_width() {
    let picker = sample_picker();
    let width = picker_render_width(&picker, 120);
    assert!(
        width < 120,
        "model picker should fit content, not fill the window"
    );
    // Content-fit: marker + the widths of the model/provider/via columns.
    // Each column is at least as wide as its header label, then grows to
    // fit the widest row (the sample entry: "gpt-5.4 ★" / "openai" / OAuth).
    let model = display_width(picker_entry_display_name(&picker.entries[0]).as_str())
        .max(display_width(picker.primary_label()));
    let provider = display_width("openai").max(display_width(picker.secondary_label(false))) + 1;
    let via = display_width(api_method_display("oauth").as_str()).max(
        display_width(picker.tertiary_label())
            + display_width(
                picker_header_count_str(picker.filtered.len(), picker.entries.len()).as_str(),
            ),
    ) + 1;
    assert_eq!(
        width,
        3 + model + provider + via,
        "model picker width should equal its content-fit column widths"
    );
}

#[test]
fn login_picker_rows_show_the_route_detail_when_it_fits() {
    let mut picker = sample_picker();
    let detail = "requires Claude Pro or Max subscription";
    picker.kind = crate::tui::PickerKind::Login;
    picker.entries[0].options[0].detail = detail.to_string();
    for (available, shown) in [(120, true), (36, false)] {
        let width = picker_render_width(&picker, available);
        assert!(width <= available);
        let columns = fit_picker_columns(&picker, " (1)", width);
        let row = picker_row_line(&picker, &picker.entries[0], true, &columns);
        assert!(row.width() <= width, "{available}: {row}");
        assert_eq!(
            row.to_string().contains(detail),
            shown,
            "{available}: {row}"
        );
        assert!(row.to_string().contains("GPT-5.4"), "{available}: {row}");
    }
}

#[test]
fn picker_render_area_centers_in_centered_mode() {
    let picker = sample_picker();
    let width = picker_render_width(&picker, 80) as u16;
    let area = Rect::new(5, 3, 80, 2);
    let horizontal_offset = area.width.saturating_sub(width) / 2;
    let render_area = Rect {
        x: area.x + horizontal_offset,
        y: area.y,
        width,
        height: area.height,
    };

    assert!(
        render_area.x > area.x,
        "content-fit picker should center when possible"
    );
    assert_eq!(render_area.width, width);
}

#[test]
fn oauth_email_is_visible_in_unselected_suggestion_rows_and_width_scan() {
    let mut picker = sample_picker();
    picker.entries.push(picker.entries[0].clone());
    picker.filtered.push(1);
    picker.selected = 1;
    picker.entries[0].options[0].api_method = "claude-oauth@personal".into();
    picker.entries[0].options[0].detail = "account f***n@example.com".into();
    let lines = model_suggestion_lines(&picker, 6);
    assert!(
        lines
            .iter()
            .any(|line| line.to_string().contains("f***n@example.com"))
    );
    let wide = picker_render_width(&picker, 160);
    assert!(wide >= display_width("oauth · f***n@example.com") + 16);
    for width in [24, 40, 60, 80, 160] {
        assert!(picker_render_width(&picker, width) <= width);
    }
    let shortened = truncate_display("oauth · f***n@example.com", 20);
    assert!(shortened.ends_with('…'));
    assert!(display_width(&shortened) <= 24);
}

#[test]
fn account_picker_width_uses_compact_two_column_layout() {
    let picker = sample_account_picker(true);
    let width = picker_render_width(&picker, 120);
    assert!(width < 60, "account picker should stay compact");
    assert!(
        width >= 18,
        "account picker should still fit title and state"
    );
}

#[test]
fn account_picker_only_shows_provider_badges_when_needed() {
    let mixed = sample_account_picker(true);
    let single = sample_account_picker(false);

    assert!(account_picker_shows_provider_badge(&mixed));
    assert!(!account_picker_shows_provider_badge(&single));

    let (mixed_title, _) = account_picker_entry_title(&mixed.entries[0], true);
    let (single_title, _) = account_picker_entry_title(&single.entries[0], false);
    assert!(mixed_title.starts_with("Claude · "));
    assert_eq!(single_title, "work");
}

#[test]
fn account_picker_fits_full_email_and_clamps_to_narrow_terminals() {
    for mixed in [false, true] {
        let mut picker = sample_account_picker(mixed);
        picker.entries[0].name = "Claude Otter · personal.account@example.com".to_string();
        let (title, _) = account_picker_entry_title(&picker.entries[0], mixed);
        let width = picker_render_width(&picker, 120);
        assert!(width >= display_width(&title) + 3 + 7);
        for available in [16, 24, 40] {
            assert!(picker_render_width(&picker, available) <= available);
        }
    }
}

#[test]
fn agent_target_picker_uses_specific_column_labels() {
    let picker = sample_agent_target_picker();

    assert!(picker.is_agent_target_picker());
    assert_eq!(picker.primary_label(), "TARGET");
    assert_eq!(picker.secondary_label(false), "MODEL");
    assert_eq!(picker.tertiary_label(), "CONFIG");
    assert!(!picker.shows_default_shortcut_hint());
}
