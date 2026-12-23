// Purpose: Check reset hints, notice text cleanup and voice captions.
// Invariants: Draw captions into a test terminal and compare visible cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/notification_tests.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn reset_status_hint_requires_openai_oauth_and_fresh_exhausted_account() {
    use crate::tui::info_widget::AuthMethod;
    let mut usage = crate::usage::OpenAIUsageData {
        openai_reset_credits: Some(crate::usage::OpenAiResetCredits {
            available_count: 2,
            available_expirations: Vec::new(),
            account_label: Some("work".into()),
            ordinary_usage_allowed: Some(false),
        }),
        fetched_at: Some(std::time::Instant::now()),
        ..Default::default()
    };
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, Some("work")),
        Some("2 resets available · expiry unknown · /reset".to_owned())
    );
    for auth in [
        AuthMethod::OpenAIApiKey,
        AuthMethod::AnthropicOAuth,
        AuthMethod::Unknown,
    ] {
        assert_eq!(openai_reset_status_hint(auth, &usage, Some("work")), None);
    }
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, Some("other")),
        None
    );
    usage
        .openai_reset_credits
        .as_mut()
        .unwrap()
        .ordinary_usage_allowed = Some(true);
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, Some("work")),
        None
    );
    usage
        .openai_reset_credits
        .as_mut()
        .unwrap()
        .ordinary_usage_allowed = Some(false);
    usage.fetched_at = None;
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, Some("work")),
        None
    );
}

#[test]
fn reset_status_hint_lists_each_expiry_and_marks_missing_metadata() {
    use crate::tui::info_widget::AuthMethod;
    let mut usage = crate::usage::OpenAIUsageData {
        openai_reset_credits: Some(crate::usage::OpenAiResetCredits {
            available_count: 4,
            available_expirations: vec![
                Some("2099-05-01T03:30:00+03:00".into()),
                Some("2099-06-01T00:00:00Z".into()),
                Some("not-a-date".into()),
            ],
            account_label: None,
            ordinary_usage_allowed: Some(false),
        }),
        fetched_at: Some(std::time::Instant::now()),
        ..Default::default()
    };
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, None).unwrap(),
        format!(
            "4 resets available · expires in {} · /reset",
            crate::usage::format_reset_time("2099-05-01T00:30:00Z")
        )
    );
    let credits = usage.openai_reset_credits.as_mut().unwrap();
    credits.available_count = 1;
    credits.available_expirations = vec![None];
    assert_eq!(
        openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, None).unwrap(),
        "1 reset available · expiry unknown · /reset"
    );
    usage.openai_reset_credits.as_mut().unwrap().available_count = 0;
    assert!(openai_reset_status_hint(AuthMethod::OpenAIOAuth, &usage, None).is_none());
}

#[test]
fn normalize_repaint_sensitive_notice_text_drops_warning_variation_selector() {
    assert_eq!(
        normalize_repaint_sensitive_notice_text("⚠️ File activity: read lines 1-9"),
        "⚠ File activity: read lines 1-9"
    );
    assert_eq!(
        normalize_repaint_sensitive_notice_text("all clear"),
        "all clear"
    );
}

#[test]
fn caption_cells_show_score_and_do_not_wrap() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut terminal = Terminal::new(TestBackend::new(18, 2)).unwrap();
    for (score, expected, prefix) in [
        (None, Color::DarkGray, "Heard:"),
        (Some((0.12, false)), Color::DarkGray, "12% Heard:"),
        (Some((0.55, false)), Color::Yellow, "55% Heard:"),
        (Some((0.94, false)), Color::Yellow, "94% Heard:"),
        (Some((0.95, true)), Color::Green, "95% Trigger:"),
    ] {
        let row = crate::tui::JarvisCaption {
            id: 1,
            text: "界".repeat(40),
            score,
        };
        terminal
            .draw(|f| f.render_widget(Paragraph::new(caption_line(&row, 18)), f.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        for (x, c) in prefix.chars().enumerate() {
            assert_eq!(buffer[(x as u16, 0)].symbol(), c.to_string());
            assert_eq!(buffer[(x as u16, 0)].fg, expected);
        }
        assert!((0..18).all(|x| buffer[(x, 1)].symbol() == " "));
    }
}
