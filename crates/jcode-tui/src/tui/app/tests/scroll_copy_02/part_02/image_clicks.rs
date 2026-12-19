// Purpose: Click labels and bodies of expanded and collapsed inline images with pointer jitter.
// Invariants: Cycle the selected image on a click and ignore genuine drags and clicks outside its width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

/// End-to-end: a real left-click on an inline image's label line maps the
/// screen point back through a recorded `ChatFrame` snapshot to the image id and
/// cycles its expand level. This exercises the full click path
/// (`handle_mouse_event` -> `try_cycle_image_expand_at` ->
/// `inline_image_expand_target_from_screen` -> `cycle_image_expand`), not just
/// the isolated helpers.
#[test]
fn test_click_on_inline_image_label_line_cycles_level() {
    use crate::tui::ui::inline_image_ui::{
        AllFit, ImageExpandLevel, InlineImageItem, build_section,
    };
    use jcode_tui_messages::PreparedChatFrame;

    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    const IMAGE_ID: u64 = 0xFEED;
    let chat_width: u16 = 80;

    // Build a real inline-image section: a `shot.png … hide` label line
    // followed by Fit-rendered placeholder rows with a scanned `image_regions`
    // entry.
    let items = vec![InlineImageItem {
        id: IMAGE_ID,
        width: 600,
        height: 400,
        label: "shot.png".to_string(),
        uses_text_fallback: true,
        collapsed_by_default: false,
    }];
    let section = build_section(&items, chat_width, 40, false, true, &AllFit);

    // Locate the label line (the one carrying the image label); the whole line
    // is the click target now that the expand badge is gone.
    let label_line = section
        .wrapped_plain_lines
        .iter()
        .position(|line| line.contains("shot.png"))
        .expect("section should contain the image label line");

    // Even with the terminal fallback note attached below the image, the Fit
    // region must remain exactly one line below the label. This adjacency is how
    // `inline_image_id_for_label_line` maps a click back to the image.
    assert!(
        section
            .image_regions
            .iter()
            .any(|r| r.hash == IMAGE_ID && r.abs_line_idx == label_line + 1),
        "expected a Fit image region anchored under the label line"
    );

    let prepared =
        std::sync::Arc::new(PreparedChatFrame::from_single(std::sync::Arc::new(section)));
    let visible_end = prepared.wrapped_plain_line_count();
    let content_area = Rect::new(0, 0, chat_width, visible_end as u16 + 1);

    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_copy_viewport_frame_snapshot_for_test(
        prepared,
        0,
        visible_end,
        content_area,
        &vec![0u16; visible_end],
    );

    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Fit,
        "image should start at Fit"
    );

    // Click the label line (button up is what fires the cycle).
    let handled = app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: content_area.x + 2,
        row: content_area.y + label_line as u16,
        modifiers: KeyModifiers::empty(),
    });
    assert!(!handled, "handled click should request an immediate redraw");
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Large,
        "first label click should expand Fit -> Large"
    );
    assert_eq!(app.status_notice(), Some("Image size: large".to_string()));

    // Large and Full have identical geometry for this landscape image, so the
    // redundant Full state is skipped and the next click returns to Fit.
    let click_label = |app: &mut App| {
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: content_area.x + 2,
            row: content_area.y + label_line as u16,
            modifiers: KeyModifiers::empty(),
        });
    };
    click_label(&mut app);
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Fit,
        "second click should skip duplicate Full geometry and return to Fit"
    );
}

#[test]
fn test_collapsed_width_bound_image_can_open() {
    use crate::tui::ui::inline_image_ui::ImageExpandLevel;
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let id = 0xCA1100;
    crate::tui::mermaid::register_inline_level_geometries(id, [(4, 80); 3]);
    assert_eq!(app.cycle_image_expand(id), ImageExpandLevel::Large);
    assert_eq!(app.cycle_image_expand(id), ImageExpandLevel::Fit);
}

/// Kitty reports mouse motion at pixel granularity, so a physically plain
/// click usually arrives as Down -> Drag(same cell) -> Up. The same-cell Drag
/// must NOT start a selection drag; the release must still fall through to the
/// label-line click handler. Regression test for "click does nothing on
/// kitty".
#[test]
fn test_kitty_jitter_click_on_image_label_still_cycles_level() {
    use crate::tui::ui::inline_image_ui::{
        AllFit, ImageExpandLevel, InlineImageItem, build_section,
    };
    use jcode_tui_messages::PreparedChatFrame;

    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    const IMAGE_ID: u64 = 0xF00D;
    let chat_width: u16 = 80;
    let items = vec![InlineImageItem {
        id: IMAGE_ID,
        width: 600,
        height: 400,
        label: "shot.png".to_string(),
        uses_text_fallback: false,
        collapsed_by_default: false,
    }];
    let section = build_section(&items, chat_width, 40, false, true, &AllFit);
    let label_line = section
        .wrapped_plain_lines
        .iter()
        .position(|line| line.contains("shot.png"))
        .expect("section should contain the image label line");
    let badge_col: u16 = 2;

    let prepared =
        std::sync::Arc::new(PreparedChatFrame::from_single(std::sync::Arc::new(section)));
    let visible_end = prepared.wrapped_plain_line_count();
    let content_area = Rect::new(0, 0, chat_width, visible_end as u16 + 1);

    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_copy_viewport_frame_snapshot_for_test(
        prepared,
        0,
        visible_end,
        content_area,
        &vec![0u16; visible_end],
    );

    let (col, row) = (
        content_area.x + badge_col,
        content_area.y + label_line as u16,
    );
    let inject = |app: &mut App, kind: MouseEventKind| {
        app.handle_mouse_event(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        });
    };

    // Down, same-cell Drag (kitty pixel jitter), Up: must count as a click.
    inject(&mut app, MouseEventKind::Down(MouseButton::Left));
    inject(&mut app, MouseEventKind::Drag(MouseButton::Left));
    inject(&mut app, MouseEventKind::Up(MouseButton::Left));

    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Large,
        "jitter click (down + same-cell drag + up) must still cycle the badge"
    );

    // A real drag to a DIFFERENT cell must still start a selection, not click.
    inject(&mut app, MouseEventKind::Down(MouseButton::Left));
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: col.saturating_sub(4),
        row,
        modifiers: KeyModifiers::empty(),
    });
    inject(&mut app, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Large,
        "a real drag ending on the badge must not fire the click handler"
    );
}

/// Clicking anywhere on the image body (its placeholder rows) must cycle the
/// expand level, exactly like the label badge. Clicks in the blank area to
/// the RIGHT of a narrow image must not.
#[test]
fn test_click_on_inline_image_body_cycles_level() {
    use crate::tui::ui::inline_image_ui::{
        AllFit, ImageExpandLevel, InlineImageItem, build_section,
    };
    use jcode_tui_messages::PreparedChatFrame;

    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    const IMAGE_ID: u64 = 0xBEEF;
    let chat_width: u16 = 80;

    let items = vec![InlineImageItem {
        id: IMAGE_ID,
        width: 320,
        height: 200,
        label: "shot.png".to_string(),
        uses_text_fallback: false,
        collapsed_by_default: false,
    }];
    let section = build_section(&items, chat_width, 40, false, true, &AllFit);
    let region = *section
        .image_regions
        .iter()
        .find(|r| r.hash == IMAGE_ID)
        .expect("section should carry the image region");
    assert!(region.width > 0, "fit regions record their rendered width");
    assert!(
        region.width < chat_width,
        "test image must be narrower than the chat so the right side is blank"
    );

    let prepared =
        std::sync::Arc::new(PreparedChatFrame::from_single(std::sync::Arc::new(section)));
    let visible_end = prepared.wrapped_plain_line_count();
    let content_area = Rect::new(0, 0, chat_width, visible_end as u16 + 1);

    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_copy_viewport_frame_snapshot_for_test(
        prepared,
        0,
        visible_end,
        content_area,
        &vec![0u16; visible_end],
    );

    assert_eq!(app.image_expand_level(IMAGE_ID), ImageExpandLevel::Fit);

    // Click in the middle of the image body (a placeholder row, inside the
    // rendered width). Down then Up, like a real terminal click.
    let body_row = content_area.y + region.abs_line_idx as u16 + 1;
    let body_col = content_area.x + region.width / 2;
    let click = |app: &mut App, col: u16, row: u16| {
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        });
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        });
    };
    click(&mut app, body_col, body_row);
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Large,
        "clicking the image body should expand Fit -> Large"
    );

    // Large and Full resolve to the same geometry for this landscape image, so
    // the click cycle must omit Full rather than showing a duplicate size.
    click(&mut app, body_col, body_row);
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Fit,
        "second body click should skip duplicate Full geometry and return to Fit"
    );

    // A click in the blank space to the right of the image must stay inert.
    let far_right = content_area.x + chat_width - 2;
    assert!(far_right > content_area.x + region.width);
    click(&mut app, far_right, body_row);
    assert_eq!(
        app.image_expand_level(IMAGE_ID),
        ImageExpandLevel::Fit,
        "clicking blank space beside the image must not cycle it"
    );
}
