// Purpose: Check composer modes, wrapping, cursor moves, overlay placement and voice preview.
// Invariants: Compare wrapped text and positions without a real terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/composer_tests.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── external: ratatui [test]
// └── external: unicode_width [test]
use super::*;
use ratatui::style::Modifier;

#[test]
fn image_tags_are_colored_without_changing_input_geometry() {
    for width in [3, 8, 80] {
        let input = "界 [image 1] hi [video 22]";
        let (lines, cursor_line, cursor_col) = wrap_input_text_with_images(
            input,
            input.len(),
            width,
            "1",
            "> ",
            Color::White,
            3,
            &|kind, number| matches!((kind, number), ("image", 1) | ("video", 22)),
        );
        let segments = wrap_input_segments(input, width);
        let mut highlighted = String::new();
        for (index, line) in lines.iter().enumerate() {
            let prefix = if index == 0 { 2 } else { 1 };
            let spans = &line.spans[prefix..];
            assert_eq!(
                spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>(),
                segments[index].text
            );
            for span in spans {
                if span.style.fg == Some(rgb(102, 204, 221)) {
                    assert!(span.style.add_modifier.contains(Modifier::BOLD));
                    highlighted.push_str(&span.content);
                }
            }
        }
        assert_eq!(highlighted, "[image 1][video 22]");
        assert_eq!(cursor_line, segments.len() - 1);
        assert_eq!(cursor_col, segments.last().unwrap().display_width);
    }
}

#[test]
fn malformed_image_tags_remain_plain_text() {
    let input = "[image ] [image x] [video 1 [image ２] [video x]";
    let (lines, _, _) = wrap_input_text(input, 0, 80, "1", "> ", Color::White, 3);
    assert!(
        lines[0].spans[2..]
            .iter()
            .all(|span| span.style == Style::default())
    );
}

#[test]
fn image_tags_warn_when_payload_is_missing() {
    let input = "[image 1] [image 2] [image 0] [image 999999999999999999999999999999]";
    let (lines, _, _) =
        wrap_input_text_with_images(input, 0, 100, "1", "> ", Color::White, 3, &|_, number| {
            number == 2
        });
    let tags: Vec<_> = lines[0]
        .spans
        .iter()
        .filter(|span| span.content.starts_with("[image"))
        .collect();
    assert_eq!(tags.len(), 4);
    for (index, tag) in tags.iter().enumerate() {
        assert_eq!(
            tag.style.fg,
            Some(if index == 1 {
                rgb(102, 204, 221)
            } else {
                rgb(255, 193, 7)
            })
        );
    }
}

#[test]
fn visual_line_move_follows_soft_wrapped_rows() {
    // 20 chars, width 10 => two visual rows, no newline in the input.
    let input = "abcdefghijklmnopqrst";
    // Cursor at col 3 of row 1 (char 13) moving up lands on col 3 of row 0.
    assert_eq!(visual_line_move(input, 13, 10, -1), Some(3));
    // And back down again.
    assert_eq!(visual_line_move(input, 3, 10, 1), Some(13));
    // Already on the first/last row => None so history recall can take over.
    assert_eq!(visual_line_move(input, 3, 10, -1), None);
    assert_eq!(visual_line_move(input, 13, 10, 1), None);
}

#[test]
fn visual_line_move_clamps_to_shorter_target_row() {
    let input = "abcdefghij\nxy";
    // Cursor at end of the short second row, up goes to col 2 of row 0.
    assert_eq!(visual_line_move(input, input.len(), 10, -1), Some(2));
    // From far along row 0, down clamps to the end of the short row.
    assert_eq!(visual_line_move(input, 8, 10, 1), Some(input.len()));
}

#[test]
fn command_suggestion_window_start_scrolls_after_visible_limit() {
    let limit = app::COMMAND_SUGGESTION_VISIBLE_LIMIT;
    assert_eq!(command_suggestion_window_start(0, limit + 3), 0);
    assert_eq!(command_suggestion_window_start(limit - 1, limit + 3), 0);
    assert_eq!(command_suggestion_window_start(limit, limit + 3), 1);
    assert_eq!(command_suggestion_window_start(limit + 2, limit + 3), 3);
}

#[test]
fn command_suggestions_overlay_prefers_space_below_input() {
    let frame = Rect::new(0, 0, 80, 20);
    let input_area = Rect::new(0, 10, 80, 1);

    assert_eq!(
        command_suggestions_overlay_rect(input_area, 3, frame),
        Some(Rect::new(0, 11, 80, 3))
    );
}

#[test]
fn command_suggestions_overlay_flips_above_at_terminal_bottom() {
    let frame = Rect::new(0, 0, 80, 20);
    let input_area = Rect::new(0, 19, 80, 1);

    assert_eq!(
        command_suggestions_overlay_rect(input_area, 3, frame),
        Some(Rect::new(0, 16, 80, 3))
    );
}

#[test]
fn command_suggestions_overlay_handles_zero_lines_and_no_space() {
    let frame = Rect::new(0, 0, 80, 20);
    let input_area = Rect::new(0, 10, 80, 1);
    assert_eq!(command_suggestions_overlay_rect(input_area, 0, frame), None);

    // Input fills the whole frame: nowhere to float, so no popover.
    let full = Rect::new(0, 0, 80, 20);
    assert_eq!(command_suggestions_overlay_rect(full, 3, frame), None);
}

#[test]
fn composer_mode_detects_shell_input_before_commands() {
    assert_eq!(
        composer_mode(" ! cargo test ", false),
        ComposerMode::ShellLocal
    );
    assert_eq!(
        composer_mode("! cargo test", true),
        ComposerMode::ShellRemote
    );
    assert_eq!(composer_mode(" /help", false), ComposerMode::SlashCommand);
    assert_eq!(composer_mode("hello", false), ComposerMode::Chat);
}

#[test]
fn shell_mode_hint_reflects_execution_target() {
    assert_eq!(
        shell_mode_hint(ComposerMode::ShellLocal),
        Some("  shell mode · Enter runs locally")
    );
    assert_eq!(
        shell_mode_hint(ComposerMode::ShellRemote),
        Some("  shell mode · Enter runs on server")
    );
    assert_eq!(shell_mode_hint(ComposerMode::Chat), None);
}

#[test]
fn shell_mode_color_is_distinct() {
    assert_eq!(shell_mode_color(), rgb(110, 214, 151));
}

fn voice_preview(recording: bool, levels: Vec<f32>) -> crate::tui::VoiceComposerPreview {
    crate::tui::VoiceComposerPreview {
        recording,
        elapsed_secs: 7,
        levels,
        live: "hello world".into(),
        hint: "Ctrl+Space send · Esc cancel".into(),
    }
}

fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn voice_waveform_row_never_exceeds_width() {
    use unicode_width::UnicodeWidthStr;
    let preview = voice_preview(true, vec![0.1; 64]);
    for width in [0usize, 5, 12, 20, 40, 80, 200] {
        let text = line_text(&voice_waveform_line(&preview, width));
        assert!(text.width() <= width.max(1), "width {width}: {text:?}");
    }
    let wide = line_text(&voice_waveform_line(&preview, 120));
    assert!(
        wide.contains("0:07") && wide.contains("Esc cancel"),
        "{wide}"
    );
    let narrow = line_text(&voice_waveform_line(&preview, 20));
    assert!(!narrow.contains("Esc"), "hint dropped first: {narrow}");
    let transcribing = line_text(&voice_waveform_line(&voice_preview(false, vec![]), 80));
    assert!(transcribing.contains("Transcribing"), "{transcribing}");
}

#[test]
fn voice_waveform_is_newest_on_the_right_and_padded() {
    let preview = voice_preview(true, vec![0.0, 0.0, 1.0]);
    let text = line_text(&voice_waveform_line(&preview, 40));
    assert!(text.contains('·'), "short history pads on the left: {text}");
    let wave_end = text.trim_end_matches(|c: char| !('\u{2800}'..='\u{28ff}').contains(&c));
    assert!(wave_end.ends_with('⣸'), "{text}");
}

#[test]
fn voice_ghost_text_wraps_after_input_without_moving_cursor() {
    let style = Style::default().italic();
    let (lines, cursor_line, cursor_col) = wrap_input_text_with_ghost(
        "fix",
        3,
        100,
        "1",
        "> ",
        Color::White,
        3,
        &|_, _| false,
        Some(("the bug", style)),
    );
    assert_eq!((cursor_line, cursor_col), (0, 3));
    let text = line_text(&lines[0]);
    assert!(text.ends_with("fix the bug"), "{text}");
    let ghost = lines[0].spans.last().unwrap();
    assert_eq!(ghost.content.as_ref(), " the bug");
    assert!(ghost.style.add_modifier.contains(Modifier::ITALIC));
}
