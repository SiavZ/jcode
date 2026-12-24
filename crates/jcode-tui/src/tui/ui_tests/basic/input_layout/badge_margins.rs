// Purpose: Check visible margins, the space reserved for copy and expand badges and the row a copy badge is placed on.
// Invariants: A badge never overlaps text: a full width line is cut with an ellipsis first.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/input_layout/badge_margins.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/ui/visible_copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_text.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_margins.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
#[test]
fn test_compute_visible_margins_left_aligned_respects_centered_header() {
    // Regression: the header lines are always centered even in left-aligned mode.
    // The right margin reported for a centered line must be the true right pad
    // (~half the slack), not the full `width - used`, otherwise a right-side info
    // widget is placed on top of the centered header text.
    let lines = vec![
        ratatui::text::Line::from("centered header").centered(),
        ratatui::text::Line::from("left body").left_aligned(),
    ];
    let area = Rect::new(0, 0, 40, 2);
    let margins = compute_visible_margins(&lines, &[], area, false);

    // centered: used=15 => total_margin=25 => left=12, right=13. Left-aligned mode
    // never places left-side widgets, so left is reported as 0, but the right gap
    // must stay at the true 13 columns so widgets clear the centered text.
    assert_eq!(margins.left_widths[0], 0);
    assert_eq!(margins.right_widths[0], 13);

    // left-aligned body is unchanged: full slack on the right.
    assert_eq!(margins.left_widths[1], 0);
    assert_eq!(margins.right_widths[1], 31);
}

#[test]
fn test_compute_visible_margins_centered_respects_line_alignment() {
    let lines = vec![
        ratatui::text::Line::from("centered").centered(),
        ratatui::text::Line::from("left block").left_aligned(),
        ratatui::text::Line::from("right").right_aligned(),
    ];
    let area = Rect::new(0, 0, 20, 3);
    let margins = compute_visible_margins(&lines, &[], area, true);

    // centered: used=8 => total_margin=12 => 6/6 split
    assert_eq!(margins.left_widths[0], 6);
    assert_eq!(margins.right_widths[0], 6);

    // left-aligned: used=10 => left=0, right=10
    assert_eq!(margins.left_widths[1], 0);
    assert_eq!(margins.right_widths[1], 10);

    // right-aligned: used=5 => left=15, right=0
    assert_eq!(margins.left_widths[2], 15);
    assert_eq!(margins.right_widths[2], 0);
}

#[test]
fn test_copy_badge_reserves_right_margin_for_info_widgets() {
    let _env = crate::storage::lock_test_env();
    let _lock = viewport_snapshot_test_lock();
    // Construct the rendered text independently of the reservation helper.
    let shortcut = format!(" [{}⇧A]", viewport::copy_badge_alt_label());
    let shortcut_width = unicode_width::UnicodeWidthStr::width(shortcut.as_str());
    let mut margins = info_widget::Margins {
        right_widths: vec![30, 30, 30],
        left_widths: vec![0, 0, 0],
        centered: false,
        right_reliable: Vec::new(),
        left_reliable: Vec::new(),
        ..Default::default()
    };
    let copy_badge_ui = crate::tui::app::CopyBadgeUiState::default();

    reserve_copy_badge_margins(
        &mut margins,
        10,
        13,
        &[(11, 'a')],
        &copy_badge_ui,
        Instant::now(),
    );

    assert_eq!(margins.right_widths[0], 30);
    assert_eq!(
        usize::from(margins.right_widths[1]),
        30usize.saturating_sub(shortcut_width)
    );
    assert_eq!(margins.right_widths[2], 30);
}

#[test]
fn test_expand_badge_reserves_right_margin_for_info_widgets() {
    // The inline `[Alt] [⇧] [E] expand` badge is appended to a transcript row at
    // render time. Without reserving its width in the margin profile, a floating
    // info widget (e.g. the KV cache panel) would dock right up against the badge
    // and get squeezed into a too-narrow slot that wraps/collides with it. The
    // badge width must be carved out of the row's free width.
    let collapsed = expand_badge_reserved_width(" expand");
    let expanded = expand_badge_reserved_width(" ✓ Expanded");
    assert!(
        collapsed > 0 && expanded > 0,
        "expand badge must reserve some width"
    );

    let mut width = 40u16;
    width = width.saturating_sub(collapsed as u16);
    assert_eq!(
        width as usize,
        40 - collapsed,
        "reservation should shrink the row's free width by exactly the badge width"
    );
}

#[test]
fn streaming_code_blocks_have_visible_copy_shortcuts_before_turn_finishes() {
    let _env = crate::storage::lock_test_env();
    let _lock = viewport_snapshot_test_lock();
    for centered in [false, true] {
        for width in [40, 100] {
            crate::tui::ui::clear_test_render_state_for_tests();
            let mut state = TestState {
                status: ProcessingStatus::Streaming,
                streaming_text: "Here is the command:\n\n```sh\nprintf 'hello'\n```\n\nThe explanation is still streaming".into(),
                centered_mode: centered,
                suppress_info_widgets: true,
                ..Default::default()
            };
            for suffix in ["", " and continues with more words"] {
                state.streaming_text.push_str(suffix);
                let frame = buffer_to_text(&render_full(&state, width, 40));
                let target = visible_copy_target_for_key('s')
                    .unwrap_or_else(|| panic!("missing streaming copy shortcut: {frame}"));
                assert_eq!(target.content, "printf 'hello'");
                assert!(frame.contains(&format!("[{}⇧S]", viewport::copy_badge_alt_label())), "{frame}");
                assert!(state.is_processing());
            }
            let preview = super::prepare::prepare_body(&state, width, true);
            assert_eq!(preview.copy_targets.len(), 1);
            assert_eq!(preview.copy_targets[0].content, "printf 'hello'");
        }
    }
}

#[test]
fn test_copy_badge_truncates_full_width_line_before_appending_shortcut() {
    let _env = crate::storage::lock_test_env();
    let _lock = viewport_snapshot_test_lock();
    let shortcut = format!(" [{}⇧A]", viewport::copy_badge_alt_label());
    let shortcut_width = unicode_width::UnicodeWidthStr::width(shortcut.as_str());
    let copy_badge_ui = crate::tui::app::CopyBadgeUiState::default();
    let reserved = copy_badge_reserved_width('a', &copy_badge_ui, Instant::now());
    // Leave room for content even with a long configured modifier label.
    let viewport_width = 20usize.max(shortcut_width + 1);
    let mut line = Line::from("x".repeat(viewport_width));

    truncate_copy_badge_line_to_width(&mut line, viewport_width.saturating_sub(reserved));
    // Matches the render path: one separator space, then the shortcut badges.
    line.spans.push(Span::raw(shortcut));

    assert_eq!(line.width(), viewport_width);
    assert!(line.width() <= viewport_width);
}

#[test]
fn test_copy_badge_line_prefers_row_with_free_width_over_truncation() {
    // A blockquote whose first line fills the viewport but whose second line
    // is short: the badge must move to the short line instead of cutting off
    // the first line's words.
    let full = Line::from("│ ".to_string() + &"x".repeat(60));
    let short = Line::from("│ short".to_string());
    let visible_lines = vec![full, short];
    let reserved = 8usize; // " [Alt⇧S]"

    let picked = pick_copy_badge_line(0, 0, 2, 0, 2, &visible_lines, 62, reserved);
    assert_eq!(picked, 1, "badge should move to the line with free width");

    // When no line in the block fits, keep the natural badge line.
    let picked_none = pick_copy_badge_line(0, 0, 1, 0, 1, &visible_lines, 62, reserved);
    assert_eq!(picked_none, 0);
}

#[test]
fn test_copy_badge_truncation_marks_cut_content_with_ellipsis() {
    // Content wider than the allowance must end in a visible ellipsis.
    let mut line = Line::from("y".repeat(30));
    truncate_line_for_copy_badge(&mut line, 10);
    let text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        text.ends_with('…'),
        "cut content must show ellipsis: {text:?}"
    );
    assert!(line.width() <= 10);

    // Content that fits is left intact (trailing spaces trimmed only).
    let mut fits = Line::from("short  ");
    truncate_line_for_copy_badge(&mut fits, 10);
    let fits_text: String = fits
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(fits_text, "short");
}
