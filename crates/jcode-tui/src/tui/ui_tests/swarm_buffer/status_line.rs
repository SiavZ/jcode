// Purpose: Check the order, compaction and colors of the overscroll status line and which facts the info widgets keep.
// Invariants: Directory, model and context stay visible at every tested width, and facts are not shown twice.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/swarm_buffer/status_line.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

fn fact_test_state(input: String, scheduled: bool) -> TestState {
    let home = jcode_env::var("HOME").unwrap_or_else(|_| "/home/test".to_string());
    let ambient_info = scheduled.then(|| info_widget::AmbientWidgetData {
        show_widget: false,
        status: crate::ambient::AmbientStatus::Idle,
        queue_count: 1,
        next_queue_preview: Some("check the build".to_string()),
        reminder_count: 1,
        next_reminder_preview: Some("check the build".to_string()),
        last_run_ago: None,
        last_summary: None,
        next_wake: None,
        next_reminder_wake: Some("in 4m".to_string()),
        budget_percent: None,
    });
    let info_widget_data = info_widget::InfoWidgetData {
        model: Some("gpt-5.6-sol".to_string()),
        reasoning_effort: Some("high".to_string()),
        context_limit: Some(256_000),
        provider_name: Some("openai".to_string()),
        auth_method: info_widget::AuthMethod::OpenAIOAuth,
        observed_context_tokens: Some(74_000),
        ambient_info,
        ..Default::default()
    };
    TestState {
        cursor_pos: input.len(),
        input,
        provider_name: Some("openai".to_string()),
        provider_model: Some("gpt-5.6-sol".to_string()),
        working_dir: Some(format!("{home}/jcode")),
        info_widget_data,
        suppress_info_widgets: true,
        display_messages: vec![DisplayMessage::assistant("last transcript line")],
        messages_version: 1,
        ..Default::default()
    }
}

fn overscroll_line_state() -> TestState {
    let mut state = fact_test_state(String::new(), false);
    state.info_widget_data.git_info = Some(info_widget::GitInfo {
        branch: "main".to_string(),
        modified: 3,
        untracked: 2,
        staged: 0,
        ahead: 1,
        behind: 0,
        dirty_files: Vec::new(),
        dirty_total: 0,
        ..Default::default()
    });
    state
}

fn overscroll_line_row(state: &TestState, width: u16) -> String {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    let backend = TestBackend::new(width, 18);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, state))
        .expect("overscroll frame");
    let rows = buffer_rows(&terminal);
    // The status line is pinned directly below the input, so it is the last
    // non-blank row of the frame (rows below it are unused viewport).
    rows.iter()
        .rev()
        .find(|row| !row.trim().is_empty())
        .cloned()
        .unwrap_or_default()
}

#[test]
fn overscroll_line_shows_this_windows_account_next_to_model() {
    let mut state = overscroll_line_state();
    state.info_widget_data.window_account = Some(info_widget::WindowAccount {
        label: "openai-fox".to_string(),
        pinned: true,
        is_default: false,
    });
    let row = overscroll_line_row(&state, 200);
    assert!(row.contains("GPT-5.6 Sol high · openai-fox"), "{row}");
    assert!(!row.contains("(default)"), "{row}");

    state.info_widget_data.window_account = Some(info_widget::WindowAccount {
        label: "openai-otter".to_string(),
        pinned: false,
        is_default: true,
    });
    let row = overscroll_line_row(&state, 200);
    assert!(row.contains("· openai-otter (default)"), "{row}");

    // Narrow lines drop the account before the model.
    let row = overscroll_line_row(&state, 40);
    assert!(row.contains("GPT-5.6 Sol"), "{row}");
    assert!(!row.contains("openai-otter"), "{row}");
}

#[test]
fn overscroll_line_orders_dir_git_context_then_model_on_the_right() {
    let row = overscroll_line_row(&overscroll_line_state(), 200);
    let dir = row.find("~/jcode").expect("dir shown");
    let branch = row.find(" main").expect("branch shown");
    let git = row.find("~3 ?2 ↑1").expect("git status shown");
    let context = row
        .find("29%")
        .expect("context percentage shown when roomy");
    let model = row.find("GPT-5.6 Sol high").expect("model shown");
    assert!(
        dir < branch && branch < git && git < context && context < model,
        "{row}"
    );
    assert!(
        row.contains("74k/256k ▰▱▱▱ 29% used"),
        "token counts and small context bar: {row}"
    );
    assert!(row.contains("OAuth") && row.contains("OpenAI"), "{row}");
    assert!(
        !row.contains("(overscroll"),
        "no countdown on the pinned line: {row}"
    );
}

#[test]
fn overscroll_line_compacts_before_dropping_and_always_keeps_dir_model_context() {
    let state = overscroll_line_state();
    let mut prev_len = usize::MAX;
    for width in (20..=200).rev() {
        let row = overscroll_line_row(&state, width);
        let trimmed = row.trim().to_string();
        if width >= 40 {
            assert!(row.contains("jcode"), "dir kept at width {width}: {row}");
            assert!(
                row.contains("GPT-5.6 Sol"),
                "model kept at width {width}: {row}"
            );
            assert!(row.contains("29%"), "context kept at width {width}: {row}");
            assert!(
                !row.contains('…'),
                "no mid-word truncation at width {width}: {row}"
            );
        }
        let len = unicode_width::UnicodeWidthStr::width(trimmed.as_str());
        assert!(len <= width as usize, "fits at width {width}: {row}");
        assert!(
            len <= prev_len,
            "must not grow as the terminal narrows, at width {width}: {row}"
        );
        prev_len = len;
    }
}

#[test]
fn overscroll_line_compact_steps_at_medium_width() {
    let row = overscroll_line_row(&overscroll_line_state(), 63);
    assert!(row.contains("~/jcode"), "{row}");
    assert!(row.contains("GPT-5.6 Sol"), "{row}");
    assert!(row.contains("29%"), "{row}");
    assert!(!row.contains('▰') && !row.contains('▱'), "{row}");
}

#[test]
fn overscroll_line_shows_remaining_account_allowance_after_provider() {
    let mut state = overscroll_line_state();
    state.info_widget_data.auth_method = info_widget::AuthMethod::OpenAIOAuth;
    state.info_widget_data.usage_info = Some(info_widget::UsageInfo {
        provider: info_widget::UsageProvider::OpenAI,
        available: true,
        five_hour: 0.25,
        seven_day: 0.60,
        ..Default::default()
    });
    let row = overscroll_line_row(&state, 200);
    assert!(row.contains("OpenAI ▰▰▱▱ 40% left"), "{row}");
    assert!(row.contains("74k/256k ▰▱▱▱ 29% used"), "{row}");
    state
        .info_widget_data
        .usage_info
        .as_mut()
        .unwrap()
        .available = false;
    let row = overscroll_line_row(&state, 200);
    assert!(row.contains("OpenAI"), "{row}");
    assert!(!row.contains("% left"), "{row}");
    for width in [20, 40, 63, 80] {
        let row = overscroll_line_row(&state, width);
        assert!(unicode_width::UnicodeWidthStr::width(row.as_str()) <= width as usize);
    }
}

#[test]
fn overscroll_model_is_pink() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    let state = overscroll_line_state();
    let mut terminal = Terminal::new(TestBackend::new(200, 18)).expect("test terminal");
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, &state))
        .expect("overscroll frame");
    let buf = terminal.backend().buffer();
    let row_at = |y: u16| -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect()
    };
    let y = (0..buf.area.height)
        .rev()
        .find(|&y| !row_at(y).trim().is_empty())
        .expect("status line rendered");
    let row = row_at(y);
    let col = row
        .find("GPT-5.6 Sol")
        .map(|byte| row[..byte].chars().count() as u16)
        .expect("model on overscroll line");
    assert_eq!(
        buf[(col, y)].fg,
        ratatui::style::Color::Rgb(255, 135, 200),
        "{row}"
    );
}

/// The selected route stays in the info panel alongside runtime and changes.
/// Each panel and directory fallback summary contains its route facts once.
#[test]
fn widgets_retain_selected_route_and_detail_without_repeating_panel_facts() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    crate::tui::info_widget::clear_widget_placements_for_tests();
    // This covers the floating detail layer. The docked info box is a fixed
    // summary panel that intentionally leads with model, context, and branch.
    crate::tui::info_widget::set_dock_disabled_for_test(true);
    let mut state = overscroll_line_state();
    state.suppress_info_widgets = false;
    state.info_widget_data.session_name = Some("sauropod".to_string());
    state.info_widget_data.service_tier = Some("priority".into());
    state.info_widget_data.context_info = Some(crate::prompt::ContextInfo {
        system_prompt_chars: 16_000,
        tool_defs_chars: 36_000,
        user_messages_chars: 40_000,
        assistant_messages_chars: 48_000,
        tool_results_chars: 164_000,
        total_chars: 304_000,
        ..Default::default()
    });
    if let Some(git) = state.info_widget_data.git_info.as_mut() {
        git.dirty_files = vec![
            info_widget::DirtyFile::new('M', "crates/a/src/agent/turn_execution.rs"),
            info_widget::DirtyFile::new('?', "notes.md"),
        ];
        git.dirty_total = 2;
    }

    let mut terminal = Terminal::new(TestBackend::new(160, 40)).expect("test terminal");
    // The Updates box is a widget box too and lists the build's latest commit
    // subjects; pin it empty so a subject like "… main …" cannot fail the scan.
    crate::tui::ui::header::set_unseen_changelog_entries_override_for_tests(Some(Vec::new()));
    for _ in 0..3 {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &state))
            .expect("frame");
    }
    crate::tui::ui::header::set_unseen_changelog_entries_override_for_tests(None);
    let rows = buffer_rows(&terminal);
    let frame = rows.join("\n");
    // Text inside rounded widget boxes only: every column from a box's left
    // edge `╭`/`│`/`╰` to its right edge on the same row.
    let widgets: String = rows
        .iter()
        .filter_map(|row| {
            let start = row.rfind(['╭', '│', '╰'])?;
            let head = &row[..start];
            let left = head.rfind(['╭', '│', '╰'])?;
            Some(row[left..].to_string())
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!widgets.is_empty(), "expected widgets:\n{frame}");

    assert!(
        widgets.contains("turn_execution.rs"),
        "Changes detail:\n{frame}"
    );
    assert!(widgets.contains("fast tier"), "Runtime detail:\n{frame}");
    for fact in [
        "GPT-5.6", "74k", "256k", "29%", "OAuth", "openai", "main", "~3", "↑1",
    ] {
        assert_eq!(
            widgets.matches(fact).count(),
            1,
            "the panel must retain {fact:?} exactly once:\n{frame}"
        );
    }
    let line = rows
        .iter()
        .rev()
        .find(|r| r.contains("~/jcode"))
        .expect("compact directory row");
    for owned in ["GPT-5.6 Sol", "74k/256k", "29%", "OAuth", "main"] {
        assert_eq!(line.matches(owned).count(), 1, "directory summary: {line}");
    }
}
