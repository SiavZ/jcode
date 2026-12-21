// Purpose: Exercise resets, remaining colors, used wording, unavailable windows and account hints.
// Invariants: Verify the shared glyphs and thresholds, omit unreported windows and check the narrow account footer in a terminal buffer.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_usage_tests.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

#[test]
fn inline_limit_bar_reuses_widget_colors_and_compacts_without_bar() {
    for (left, expected_color) in [
        (100, rgb(100, 200, 100)),
        (51, rgb(100, 200, 100)),
        (50, rgb(255, 200, 100)),
        (21, rgb(255, 200, 100)),
        (20, rgb(255, 100, 100)),
        (0, rgb(255, 100, 100)),
    ] {
        for used in [false, true] {
            let spans = render_inline_limit_bar(left, 4, used);
            assert_eq!(
                spans[0].content.chars().count() + spans[1].content.chars().count(),
                4
            );
            assert_eq!(spans[0].style.fg, Some(expected_color));
            assert_eq!(spans[2].style.fg, Some(expected_color));
            let compact = render_inline_limit_bar(left, 0, used);
            assert!(compact[0].content.is_empty() && compact[1].content.is_empty());
            assert_eq!(compact[2], spans[2]);
        }
    }
}

#[test]
fn usage_footer_metadata_covers_provider_paths() {
    for provider in [
        UsageProvider::Anthropic,
        UsageProvider::Copilot,
        UsageProvider::CostBased,
    ] {
        let data = InfoWidgetData {
            usage_info: Some(UsageInfo {
                provider,
                available: true,
                primary_limit_label: Some("5-hour".into()),
                input_tokens: 3000,
                output_tokens: 1000,
                total_cost: 0.04,
                ..Default::default()
            }),
            ..Default::default()
        };
        let card = render_usage_widget(&data, Rect::new(0, 0, 40, 3));
        assert!(card.footer.is_some());
    }
    let info = UsageInfo {
        input_tokens: 3000,
        output_tokens: 1000,
        total_cost: 0.04,
        ..Default::default()
    };
    assert_eq!(token_output_share(&info), "25% output");
    for (available, limit_reached) in [(false, false), (true, true)] {
        let data = InfoWidgetData {
            usage_info: Some(UsageInfo {
                provider: UsageProvider::Anthropic,
                available,
                limit_reached,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(
            render_usage_widget(&data, Rect::new(0, 0, 40, 3))
                .footer
                .is_some()
        );
    }
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn partial_copilot_tokens_do_not_imply_a_cost_or_output_share() {
    let info = UsageInfo {
        provider: UsageProvider::Copilot,
        available: true,
        tokens_partial: true,
        input_tokens: 42,
        ..Default::default()
    };
    let rows = render_usage_compact(&info, 40, false);
    assert_eq!(rows.len(), 1);
    assert_eq!(line_text(&rows[0]), "42 in + ? out · partial tokens");
    let data = InfoWidgetData {
        usage_info: Some(info),
        ..Default::default()
    };
    let card = render_usage_widget(&data, Rect::new(0, 0, 27, 1));
    assert_eq!(line_text(card.footer.as_ref().unwrap()), "partial tokens");
}

#[test]
fn usage_bar_shows_reset_countdown_before_exhaustion() {
    let text = line_text(&render_labeled_bar(
        "5-hour",
        38,
        62,
        Some("4h 5m"),
        40,
        false,
    ));

    assert!(text.contains("62% left · 4h 5m"));
    assert!(UnicodeWidthStr::width(text.as_str()) <= 40);
}

#[test]
fn usage_bar_keeps_wording_unambiguous_within_narrow_width() {
    let text = line_text(&render_labeled_bar(
        "Weekly",
        19,
        81,
        Some("1d 4h"),
        23,
        true,
    ));

    assert!(text.contains("19% used"));
    assert!(!text.contains("1d 4h"));
    assert!(UnicodeWidthStr::width(text.as_str()) <= 23);
    assert!(text.contains('▰') || text.contains('▱'));
}

#[test]
fn used_wording_does_not_change_remaining_budget_color_thresholds() {
    let left = render_labeled_bar("5-hour", 85, 15, None, 24, false);
    let used = render_labeled_bar("5-hour", 85, 15, None, 24, true);

    assert!(line_text(&left).contains("15% left"));
    assert!(line_text(&used).contains("85% used"));
    assert_eq!(left.spans[1].style.fg, Some(rgb(255, 100, 100)));
    assert_eq!(used.spans[1].style.fg, left.spans[1].style.fg);
}

#[test]
fn exhausted_usage_bar_preserves_resets_wording_and_width() {
    let text = line_text(&render_labeled_bar("5-hour", 100, 0, Some("12m"), 24, true));

    assert!(text.contains("resets 12m"));
    assert!(!text.contains("0% left"));
    assert!(!text.contains("100% used"));
    assert!(UnicodeWidthStr::width(text.as_str()) <= 24);
}

#[test]
fn unavailable_anthropic_usage_is_explicit_not_silently_hidden() {
    let info = UsageInfo {
        provider: UsageProvider::Anthropic,
        available: false,
        ..Default::default()
    };

    let text = render_usage_compact(&info, 50, false)
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Usage unavailable"));
}

#[test]
fn openai_monthly_usage_renders_only_the_reported_window() {
    let info = UsageInfo {
        provider: UsageProvider::OpenAI,
        primary_limit_label: Some("Monthly".to_string()),
        five_hour: 1.0,
        available: true,
        ..Default::default()
    };

    let lines = render_usage_compact(&info, 40, false);
    let text = lines.iter().map(line_text).collect::<Vec<_>>().join("\n");

    assert!(text.contains("Monthly"));
    assert!(!text.contains("5-hour"));
    assert!(!text.contains("Weekly"));
    assert_eq!(lines.len(), 2); // Provider label plus one quota bar.
}

#[test]
fn usage_widget_shows_masked_account_and_drops_it_when_narrow() {
    let info = UsageInfo {
        provider: UsageProvider::OpenAI,
        primary_limit_label: Some("7-day".to_string()),
        five_hour: 0.4,
        available: true,
        account_hint: Some("j***5@gmail.com".to_string()),
        ..Default::default()
    };

    let wide = render_usage_compact(&info, 48, false);
    assert_eq!(line_text(&wide[0]), "OpenAI limits · j***5@gmail.com");
    let narrow = render_usage_compact(&info, 20, false);
    assert_eq!(line_text(&narrow[0]), "OpenAI limits");

    let data = InfoWidgetData {
        usage_info: Some(info.clone()),
        ..Default::default()
    };
    let framed = render_usage_widget(&data, Rect::new(0, 0, 40, 3));
    let all = framed.all_lines().iter().map(line_text).collect::<Vec<_>>();
    assert!(all.iter().any(|line| line == "j***5@gmail.com"));

    let exhausted = InfoWidgetData {
        usage_info: Some(UsageInfo {
            limit_reached: true,
            ..info
        }),
        ..Default::default()
    };
    let framed = render_usage_widget(&exhausted, Rect::new(0, 0, 40, 3));
    let all = framed.all_lines().iter().map(line_text).collect::<Vec<_>>();
    assert!(all.iter().any(|line| line == "j***5@gmail.com"));
}

#[test]
fn usage_widget_account_hint_survives_the_real_narrow_widget_width() {
    let data = InfoWidgetData {
        usage_info: Some(UsageInfo {
            provider: UsageProvider::Anthropic,
            primary_limit_label: Some("5-hour".to_string()),
            five_hour: 0.4,
            available: true,
            account_hint: Some("j***5@gmail.com".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    // Live layout places the usage widget at 29 columns.
    let framed = render_usage_widget(&data, Rect::new(0, 0, 27, 2));
    let backend = ratatui::backend::TestBackend::new(29, 4);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            let block = framed.apply(ratatui::widgets::Block::bordered(), 29);
            f.render_widget(block, Rect::new(0, 0, 29, 4));
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..4)
        .map(|y| (0..29).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    assert!(rows[0].contains("Anthropic limits"), "{rows:?}");
    assert!(rows[3].contains("j***5@gmail.com"), "{rows:?}");
    assert!(rows[3].ends_with("j***5@gmail.com ┘"), "{rows:?}");
}
