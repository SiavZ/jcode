// Purpose: Check anchor buckets, fallback placement and staged payload cleanup.
// Invariants: Use a small generated PNG and no real terminal graphics.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image_tests/anchors.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests.rs
// ├── external: base64 [test]
// └── external: image [test]
use super::*;

/// 1x1 transparent PNG, used to exercise the real header parse.
const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn rendered_image(
    anchor: Option<crate::session::RenderedImageAnchor>,
) -> crate::session::RenderedImage {
    crate::session::RenderedImage {
        history_message_index: None,
        media_type: "image/png".to_string(),
        data: TINY_PNG_B64.to_string(),
        label: Some("tiny.png".to_string()),
        source: crate::session::RenderedImageSource::ToolResult {
            tool_name: "read".to_string(),
        },
        anchor,
    }
}

#[test]
fn resolve_anchored_items_buckets_by_anchor() {
    let images = vec![
        rendered_image(Some(crate::session::RenderedImageAnchor::ToolCall {
            id: "tool-1".to_string(),
        })),
        rendered_image(Some(crate::session::RenderedImageAnchor::UserPrompt {
            ordinal: 2,
        })),
        rendered_image(None),
    ];
    let anchored = resolve_anchored_items(&images);
    assert!(anchored.has_anchored());
    assert_eq!(anchored.by_tool.get("tool-1").map(Vec::len), Some(1));
    assert_eq!(anchored.by_prompt.get(&2).map(Vec::len), Some(1));
    assert_eq!(anchored.unanchored.len(), 1);
}

#[test]
fn unplaced_images_keep_a_stable_order() {
    let labels: Vec<String> = (0..20).map(|n| format!("tool-{n:02}")).collect();
    let images: Vec<_> = labels
        .iter()
        .rev()
        .map(|id| {
            let mut image = rendered_image(Some(crate::session::RenderedImageAnchor::ToolCall {
                id: id.clone(),
            }));
            image.label = Some(id.clone());
            image
        })
        .collect();
    let unplaced: Vec<String> = resolve_anchored_items(&images)
        .unplaced_items(&[])
        .into_iter()
        .map(|item| item.label)
        .collect();
    assert_eq!(unplaced, labels);
}

#[test]
fn resolving_hidden_images_does_not_stage_payload_bytes() {
    use base64::Engine as _;
    use image::ImageEncoder as _;

    clear_staged_payloads();
    let pixels = image::RgbaImage::from_pixel(3, 2, image::Rgba([91, 37, 211, 255]));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(pixels.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
        .expect("encode fixture");
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    let image = crate::session::RenderedImage {
        history_message_index: None,
        media_type: "image/png".to_string(),
        data,
        label: Some("hidden-fixture.png".to_string()),
        source: crate::session::RenderedImageSource::ToolResult {
            tool_name: "read".to_string(),
        },
        anchor: None,
    };
    let id = mermaid::inline_image_id(&image.media_type, &image.data);

    let resolved = resolve_anchored_items_inner(std::slice::from_ref(&image), false);
    assert_eq!(resolved.unanchored.len(), 1, "metadata still resolves");
    assert!(
        PAYLOAD_REGISTRY.lock().unwrap().get(id).is_none(),
        "hidden image payload must not be copied into the staging registry"
    );

    let visible = resolve_anchored_items_inner(std::slice::from_ref(&image), true);
    assert_eq!(visible.unanchored.len(), 1);
    assert!(
        PAYLOAD_REGISTRY.lock().unwrap().get(id).is_some(),
        "visible image payload should be staged for lazy materialization"
    );
    PAYLOAD_REGISTRY.lock().unwrap().remove(id);
}

#[test]
fn clearing_staged_payloads_invalidates_resolved_image_cache() {
    PAYLOAD_RESTAGE_ALL.store(false, Ordering::Release);
    *ANCHORED_CACHE.lock().unwrap() = Some((
        ((1, 99), true),
        std::sync::Arc::new(AnchoredInlineImages::default()),
    ));
    clear_staged_payloads();
    assert!(
        ANCHORED_CACHE.lock().unwrap().is_none(),
        "showing images again must resolve and restage their payloads"
    );
    assert!(
        PAYLOAD_RESTAGE_ALL.load(Ordering::Acquire),
        "a prepared-frame cache hit must know that every payload needs restaging"
    );
}

#[test]
fn unplaced_items_falls_back_for_missing_anchor_targets() {
    use jcode_tui_messages::DisplayMessage;

    let images = vec![
        rendered_image(Some(crate::session::RenderedImageAnchor::ToolCall {
            id: "tool-present".to_string(),
        })),
        rendered_image(Some(crate::session::RenderedImageAnchor::ToolCall {
            id: "tool-missing".to_string(),
        })),
        rendered_image(Some(crate::session::RenderedImageAnchor::UserPrompt {
            ordinal: 0,
        })),
        rendered_image(Some(crate::session::RenderedImageAnchor::UserPrompt {
            ordinal: 5,
        })),
        rendered_image(None),
    ];
    let anchored = resolve_anchored_items(&images);

    let tool_call = crate::message::ToolCall {
        id: "tool-present".to_string(),
        name: "read".to_string(),
        input: serde_json::Value::Null,
        intent: None,
        thought_signature: None,
    };
    let messages = vec![
        DisplayMessage::user("show me"),
        DisplayMessage::tool("output", tool_call),
    ];

    let unplaced = anchored.unplaced_items(&messages);
    // tool-missing (1) + prompt ordinal 5 (1) + unanchored (1) = 3.
    // tool-present and prompt 0 are placed in the body, not here.
    assert_eq!(unplaced.len(), 3);
}

#[test]
fn anchored_image_lines_round_trip_through_region_scan() {
    let items = vec![item(600, 400)];
    let lines = anchored_image_lines(&items, 80, true, &AllFit);
    // Find the marker line and verify its geometry parse.
    let parsed: Vec<(u64, u16, u16)> = lines
        .iter()
        .filter_map(mermaid::parse_inline_image_placeholder)
        .collect();
    assert_eq!(parsed.len(), 1);
    let (hash, rows, cols) = parsed[0];
    assert_eq!(hash, 0xABCD);
    let (expected_rows, expected_cols) = fit_geometry_anchored(600, 400, 80, ImageExpandLevel::Fit);
    assert_eq!(rows, expected_rows);
    assert_eq!(cols, expected_cols);
    // Marker line is followed by rows-1 blank placeholder lines.
    let marker_idx = lines
        .iter()
        .position(|line| mermaid::parse_inline_image_placeholder(line).is_some())
        .unwrap();
    for offset in 1..rows as usize {
        let line = &lines[marker_idx + offset];
        assert!(
            jcode_tui_render::line_plain_text(line).trim().is_empty(),
            "placeholder row {offset} should be blank"
        );
    }
}
