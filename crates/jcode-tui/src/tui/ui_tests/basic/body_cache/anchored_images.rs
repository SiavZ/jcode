// Purpose: Check that tool images are anchored after their tool message and follow the pin and visibility settings.
// Invariants: Full and incremental preparation place an anchored image after the message that produced it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/body_cache/anchored_images.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache.rs
// └── crates/jcode-tui/src/tui/ui_tests/mod.rs
#[test]
fn test_prepare_body_anchors_tool_image_after_tool_message() {
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("read the screenshot"),
            DisplayMessage::tool("read shot.png", read_tool_call("tool-img-1")),
            DisplayMessage::assistant("that is a screenshot"),
        ],
        messages_version: 1,
        side_pane_images: vec![anchored_tool_image("tool-img-1")],
        pin_images: true,
        inline_images_visible: true,
        ..Default::default()
    };

    let prepared = super::prepare::prepare_body(&state, 80, false);
    assert_eq!(
        prepared.image_regions.len(),
        1,
        "anchored image should produce exactly one Fit region in the body"
    );
    let region = &prepared.image_regions[0];
    assert_eq!(region.render, jcode_tui_messages::ImageRegionRender::Fit);
    assert!(region.width > 0);
    assert!(region.height > 0, "tool images are shown by default");

    // The region must sit between the tool message and the assistant reply.
    let plain = &prepared.wrapped_plain_lines;
    let assistant_line = plain
        .iter()
        .position(|line| line.contains("that is a screenshot"))
        .expect("assistant reply should render");
    assert!(
        region.abs_line_idx < assistant_line,
        "image region (line {}) should render before the assistant reply (line {})",
        region.abs_line_idx,
        assistant_line
    );
    let label_line = plain
        .iter()
        .position(|line| line.contains("shot.png") && line.contains("1×1"))
        .expect("image label line should render");
    assert!(
        label_line < region.abs_line_idx,
        "label should sit directly above the image region"
    );
}

#[test]
fn test_prepare_body_incremental_anchors_image_on_new_tool_message() {
    let base_state = TestState {
        display_messages: vec![DisplayMessage::user("read the screenshot")],
        messages_version: 1,
        pin_images: true,
        inline_images_visible: true,
        ..Default::default()
    };
    let grown_state = TestState {
        display_messages: vec![
            DisplayMessage::user("read the screenshot"),
            DisplayMessage::tool("read shot.png", read_tool_call("tool-img-2")),
        ],
        messages_version: 2,
        side_pane_images: vec![anchored_tool_image("tool-img-2")],
        pin_images: true,
        inline_images_visible: true,
        ..Default::default()
    };

    let prepared = Arc::new(super::prepare::prepare_body(&base_state, 80, false));
    assert!(prepared.image_regions.is_empty());
    let incremented = super::prepare::prepare_body_incremental(&grown_state, 80, prepared, 1);
    assert_eq!(
        incremented.image_regions.len(),
        1,
        "incremental append should inject the anchored image region"
    );
    assert_eq!(
        incremented.image_regions[0].render,
        jcode_tui_messages::ImageRegionRender::Fit
    );

    // Incremental output must match a full rebuild.
    let full = super::prepare::prepare_body(&grown_state, 80, false);
    assert_eq!(full.image_regions.len(), 1);
    assert_eq!(
        full.image_regions[0].abs_line_idx,
        incremented.image_regions[0].abs_line_idx
    );
}

#[test]
fn test_prepare_body_skips_anchored_images_when_pin_images_off() {
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("read the screenshot"),
            DisplayMessage::tool("read shot.png", read_tool_call("tool-img-3")),
        ],
        messages_version: 1,
        side_pane_images: vec![anchored_tool_image("tool-img-3")],
        pin_images: false,
        inline_images_visible: true,
        ..Default::default()
    };

    let prepared = super::prepare::prepare_body(&state, 80, false);
    assert!(
        prepared.image_regions.is_empty(),
        "hidden images must not inject regions into the body"
    );
}

#[test]
fn test_prepare_body_collapses_anchored_images_when_inline_images_hidden() {
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("read the screenshot"),
            DisplayMessage::tool("read shot.png", read_tool_call("tool-img-4")),
        ],
        messages_version: 1,
        side_pane_images: vec![anchored_tool_image("tool-img-4")],
        pin_images: true,
        inline_images_visible: false,
        ..Default::default()
    };

    let prepared = super::prepare::prepare_body(&state, 80, false);
    assert!(
        prepared
            .image_regions
            .iter()
            .all(|region| region.height == 0),
        "collapsed images must not emit drawable regions"
    );
    let text = prepared.wrapped_plain_lines.join("\n");
    assert!(
        text.contains("shot.png"),
        "label stub should remain visible: {text:?}"
    );
    assert!(
        text.contains("show image"),
        "show badge should render on the stub: {text:?}"
    );
}
