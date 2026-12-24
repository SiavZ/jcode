// Purpose: Check first prompt placement, input wrapping and line counts, the file diff cache and diagram pane minimums.
// Invariants: Wrapped input keeps the cursor position and counts display cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/input_layout.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_status.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout/badge_margins.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── external: ratatui [test]
// └── external: tempfile [test]
#[test]
fn first_prompt_preserves_welcome_header_spacing() {
    // Hold the env lock (before the render lock, matching the env-then-render
    // order) so a sibling test's JCODE_IDLE_ANIMATION override cannot turn the
    // idle donut on for the welcome frame only.
    let _env = crate::storage::lock_test_env();
    crate::config::invalidate_config_cache();
    let _lock = viewport_snapshot_test_lock();
    for (width, height) in [(80, 40), (100, 60), (60, 80)] {
        for centered in [false, true] {
            crate::tui::ui::clear_test_render_state_for_tests();
            let mut state = TestState {
                input: "FIRST PROMPT".into(),
                centered_mode: centered,
                suppress_info_widgets: true,
                ..Default::default()
            };
            let welcome = buffer_to_text(&render_full(&state, width, height));
            // Unseen release notes may fill all the space above the header.
            // Track a persistent header row, not the first nonblank screen row.
            let header_y = welcome
                .lines()
                .position(|line| line.contains("/model to switch"))
                .unwrap();
            assert!(header_y > 0, "header is below the top: {welcome}");

            state.input.clear();
            state
                .display_messages
                .push(DisplayMessage::user("FIRST PROMPT"));
            state.messages_version += 1;
            let submitted = buffer_to_text(&render_full(&state, width, height));
            assert_eq!(
                submitted
                    .lines()
                    .position(|line| line.contains("/model to switch")),
                Some(header_y),
                "submitting must not jump the transcript to the top ({width}x{height} centered={centered}):\nWELCOME:\n{welcome}\nSUBMITTED:\n{submitted}"
            );
            let prompt_y = submitted
                .lines()
                .position(|line| line.contains("FIRST PROMPT"))
                .unwrap();
            assert!(prompt_y > header_y, "prompt should remain below the header");
            assert_eq!(crate::tui::ui::last_resolved_chat_scroll(), 0);
        }
    }
}

#[test]
fn first_prompt_stays_visible_with_widgets_during_processing_at_47x51() {
    let _lock = viewport_snapshot_test_lock();
    pin_full_tier();
    const PROMPT: &str = "PROMPT_SENTINEL";
    const WIDGET: &str = "WIDGET_SENTINEL";

    // Keep one terminal through every transition, exercising buffer diffing as
    // well as layout. Unit preparation still bypasses production caches.
    for centered in [false, true] {
        for scrollbar in [false, true] {
            crate::tui::ui::clear_test_render_state_for_tests();
            info_widget::clear_widget_placements_for_tests();
            assert!(info_widget::is_enabled());
            let mut state = TestState {
                input: PROMPT.into(),
                centered_mode: centered,
                chat_native_scrollbar: scrollbar,
                info_widget_data: info_widget::InfoWidgetData {
                    model: Some("gpt-5.6-sol".into()),
                    // Use a detail fact: session identity is not a widget row.
                    upstream_provider: Some(WIDGET.into()),
                    reasoning_effort: Some("high".into()),
                    context_limit: Some(256_000),
                    observed_context_tokens: Some(1_000),
                    provider_name: Some("openai".into()),
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut terminal = Terminal::new(TestBackend::new(47, 51)).unwrap();
            for _ in 0..5 {
                terminal.draw(|frame| draw(frame, &state)).unwrap();
            }
            state.input.clear();
            state.display_messages.push(DisplayMessage::user(PROMPT));
            state.messages_version += 1;
            request_tail_follow_snap();
            let mut saw_widget = false;

            for (phase, status, stream) in [
                ("sending", ProcessingStatus::Sending, ""),
                ("thinking", ProcessingStatus::Thinking(Instant::now()), ""),
                ("first token", ProcessingStatus::Streaming, "I"),
                (
                    "streaming",
                    ProcessingStatus::Streaming,
                    "I will investigate.\n\nFirst I will inspect the rendering paths.",
                ),
            ] {
                state.status = status;
                state.streaming_text = stream.into();
                let phase_start_ms = state.now_ms;
                for elapsed_ms in [0, 16, 100, 225, 450, 500] {
                    state.now_ms = phase_start_ms + elapsed_ms;
                    state.anim_elapsed = state.now_ms as f32 / 1000.0;
                    terminal.draw(|frame| draw(frame, &state)).unwrap();
                    let text = buffer_to_text(&terminal);
                    let area = last_layout_snapshot().unwrap().messages_area;
                    let chat = text
                        .lines()
                        .skip(area.y as usize)
                        .take(area.height as usize)
                        .collect::<Vec<_>>()
                        .join("\n");
                    saw_widget |= chat.contains(WIDGET);
                    assert!(
                        chat.contains(PROMPT),
                        "prompt disappeared: phase={phase}, centered={centered}, scrollbar={scrollbar}, now={}, area={area:?}, scroll={}, total={}\n{text}",
                        state.now_ms,
                        last_resolved_chat_scroll(),
                        last_total_wrapped_lines()
                    );
                }
            }
            state
                .display_messages
                .push(DisplayMessage::assistant(std::mem::take(
                    &mut state.streaming_text,
                )));
            state.messages_version += 1;
            state.status = ProcessingStatus::Idle;
            terminal.draw(|frame| draw(frame, &state)).unwrap();
            assert!(buffer_to_text(&terminal).contains(PROMPT));
            assert!(
                saw_widget,
                "fixture must actually paint a widget: centered={centered}, scrollbar={scrollbar}"
            );
        }
    }
    info_widget::clear_widget_placements_for_tests();
}

#[test]
fn test_file_diff_cache_reuses_entry_when_signature_matches() {
    let _lock = viewport_snapshot_test_lock();
    let temp = tempfile::NamedTempFile::new().expect("temp file");
    std::fs::write(temp.path(), "fn main() {}\n").expect("write file");
    let path = temp.path().to_string_lossy().to_string();

    let state = file_diff_cache();
    {
        let mut cache = state.lock().expect("cache lock");
        cache.entries.clear();
        cache.order.clear();
        let key = FileDiffCacheKey {
            file_path: path.clone(),
            msg_index: 1,
        };
        cache.insert(
            key,
            FileDiffViewCacheEntry {
                file_sig: file_content_signature(&path),
                rows: vec![file_diff_ui::FileDiffDisplayRow {
                    prefix: String::new(),
                    text: "cached".to_string(),
                    kind: file_diff_ui::FileDiffDisplayRowKind::Placeholder,
                }],
                rendered_rows: vec![Some(Line::from("cached"))],
                first_change_line: 0,
                additions: 1,
                deletions: 0,
                file_ext: None,
            },
        );
    }

    let mut messages = (*make_prepared_messages_with_content_bytes(4, "edit")).clone();
    messages.edit_tool_ranges = vec![EditToolRange {
        edit_index: 0,
        msg_index: 1,
        file_path: path.clone(),
        start_line: 0,
        end_line: 1,
        expandable: true,
    }];
    let prepared = make_prepared_chat_frame(Arc::new(messages));
    let app = TestState::default();
    let draw_pane = || {
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).expect("test terminal");
        terminal
            .draw(|frame| {
                let area = frame.area();
                draw_file_diff_view(frame, area, &app, &prepared, 0, false);
            })
            .expect("file diff pane");
        buffer_to_text(&terminal)
    };

    let unchanged = draw_pane();
    assert!(unchanged.contains("cached"), "{unchanged}");

    std::fs::write(&path, "fn changed_on_disk() {}\n").expect("rewrite file");
    let changed = draw_pane();
    assert!(changed.contains("changed_on_disk"), "{changed}");
    assert!(!changed.contains("cached"), "{changed}");
}

#[test]
fn test_calculate_input_lines_single_line() {
    assert_eq!(calculate_input_lines("hello", 80), 1);
    assert_eq!(calculate_input_lines("hello world", 80), 1);
}

#[test]
fn test_calculate_input_lines_wrapped() {
    // 10 chars with width 5 = 2 lines
    assert_eq!(calculate_input_lines("aaaaaaaaaa", 5), 2);
    // 15 chars with width 5 = 3 lines
    assert_eq!(calculate_input_lines("aaaaaaaaaaaaaaa", 5), 3);
}

#[test]
fn test_calculate_input_lines_with_newlines() {
    // Two lines separated by newline
    assert_eq!(calculate_input_lines("hello\nworld", 80), 2);
    // Three lines
    assert_eq!(calculate_input_lines("a\nb\nc", 80), 3);
    // Trailing newline
    assert_eq!(calculate_input_lines("hello\n", 80), 2);
}

#[test]
fn test_calculate_input_lines_newlines_and_wrapping() {
    // First line wraps (10 chars / 5 = 2), second line is short (1)
    assert_eq!(calculate_input_lines("aaaaaaaaaa\nb", 5), 3);
}

#[test]
fn test_calculate_input_lines_zero_width() {
    assert_eq!(calculate_input_lines("hello", 0), 1);
}

#[test]
fn test_wrap_input_text_empty() {
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("", 0, 80, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 1);
    assert_eq!(cursor_line, 0);
    assert_eq!(cursor_col, 0);
}

#[test]
fn test_wrap_input_text_simple() {
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("hello", 5, 80, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 1);
    assert_eq!(cursor_line, 0);
    assert_eq!(cursor_col, 5); // cursor at end
}

#[test]
fn test_wrap_input_text_cursor_middle() {
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("hello world", 6, 80, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 1);
    assert_eq!(cursor_line, 0);
    assert_eq!(cursor_col, 6); // cursor at 'w'
}

#[test]
fn test_wrap_input_text_wrapping() {
    // 10 chars with width 5 = 2 lines
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("aaaaaaaaaa", 7, 5, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 2);
    assert_eq!(cursor_line, 1); // second line
    assert_eq!(cursor_col, 2); // 7 - 5 = 2
}

#[test]
fn test_wrap_input_text_with_newlines() {
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("hello\nworld", 6, 80, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 2);
    assert_eq!(cursor_line, 1); // second line (after newline)
    assert_eq!(cursor_col, 0); // at start of 'world'
}

#[test]
fn test_wrap_input_text_cursor_at_end_of_wrapped() {
    // 10 chars with width 5, cursor at position 10 (end)
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("aaaaaaaaaa", 10, 5, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 2);
    assert_eq!(cursor_line, 1);
    assert_eq!(cursor_col, 5);
}

#[test]
fn test_wrap_input_text_many_lines() {
    // Create text that spans 15 lines when wrapped to width 10
    let text = "a".repeat(150);
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text(&text, 145, 10, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 15);
    assert_eq!(cursor_line, 14); // last line
    assert_eq!(cursor_col, 5); // 145 % 10 = 5
}

#[test]
fn test_wrap_input_text_multiple_newlines() {
    let (lines, cursor_line, cursor_col) =
        input_ui::wrap_input_text("a\nb\nc\nd", 6, 80, "1", "> ", user_color(), 3);
    assert_eq!(lines.len(), 4);
    assert_eq!(cursor_line, 3); // on 'd' line
    assert_eq!(cursor_col, 0);
}

#[test]
fn test_wrapped_input_line_count_respects_two_digit_prompt_width() {
    let mut app = TestState {
        input: "abcdefghijk".to_string(),
        cursor_pos: "abcdefghijk".len(),
        ..Default::default()
    };
    for _ in 0..9 {
        app.display_messages.push(DisplayMessage {
            role: "user".to_string(),
            content: "previous".to_string(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        });
    }

    // Old layout math effectively used width 11 here (14 total - hardcoded prompt width 3),
    // which incorrectly fit this input on a single line. The real prompt is "10> ", width 4,
    // so the wrapped renderer only has 10 columns and must use 2 lines.
    assert_eq!(calculate_input_lines(app.input(), 11), 1);
    assert_eq!(input_ui::wrapped_input_line_count(&app, 14, 10), 2);
}

#[test]
fn test_estimate_pinned_diagram_pane_width_scales_to_height() {
    let diagram = info_widget::DiagramInfo {
        hash: 1,
        width: 800,
        height: 600,
        label: None,
    };
    let width = estimate_pinned_diagram_pane_width_with_font(&diagram, 20, 24, Some((8, 16)));
    assert_eq!(width, 50);
}

#[test]
fn test_estimate_pinned_diagram_pane_width_respects_minimum() {
    let diagram = info_widget::DiagramInfo {
        hash: 2,
        width: 120,
        height: 120,
        label: None,
    };
    let width = estimate_pinned_diagram_pane_width_with_font(&diagram, 10, 24, Some((8, 16)));
    assert_eq!(width, 24);
}

#[test]
fn test_idle_donut_reserved_height_absorbs_composer_growth() {
    // No donut: nothing reserved regardless of composer size.
    assert_eq!(idle_donut_reserved_height(false, 1), 0);
    assert_eq!(idle_donut_reserved_height(false, 9), 0);

    // Resting composer (1 row input, no hints): full donut reservation.
    assert_eq!(idle_donut_reserved_height(true, 1), 14);

    // Slash menu open (1 input row + 8 suggestion rows = 9): the extra 8 rows
    // come out of the donut so the transcript above does not shift.
    assert_eq!(idle_donut_reserved_height(true, 9), 6);

    // Pathologically tall composer: reservation bottoms out at zero.
    assert_eq!(idle_donut_reserved_height(true, 40), 0);
}

include!("input_layout/badge_margins.rs");
