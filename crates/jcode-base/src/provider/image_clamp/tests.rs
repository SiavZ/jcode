// Purpose: Exercise image preflight, resizing, conversion, relabeling and omission across conversation histories.
// Invariants: Compare the shared decode with the baseline and check both image count thresholds and encoded byte limits.
// Outbound module/file tree:
// crates/jcode-base/src/provider/image_clamp/tests.rs
// ├── crates/jcode-base/src/image_normalize.rs
// ├── crates/jcode-base/src/provider/image_clamp.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: base64 [test]
// ├── external: image [test]
// └── external: std [test]
use super::*;
use image::{ImageFormat, RgbImage};
use jcode_message_types::Role;

fn encode_png(w: u32, h: u32) -> String {
    let img = RgbImage::from_pixel(w, h, image::Rgb([10, 20, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

/// Encode a high-entropy (noise) PNG so the payload barely compresses and
/// reliably exceeds the per-image base64 byte cap. Solid-color PNGs compress
/// to a few KB and cannot exercise the byte path.
fn encode_noise_png(w: u32, h: u32) -> String {
    let mut img = RgbImage::new(w, h);
    // Simple deterministic LCG so the test is reproducible.
    let mut state: u32 = 0x1234_5678;
    for pixel in img.pixels_mut() {
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        *pixel = image::Rgb([next(), next(), next()]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn image_message(data: String) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::Image {
            media_type: "image/png".to_string(),
            data,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn image_message_with(media_type: &str, data: String) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::Image {
            media_type: media_type.to_string(),
            data,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn encode_jpeg_b64(w: u32, h: u32) -> String {
    let img = RgbImage::from_pixel(w, h, image::Rgb([200, 100, 50]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Jpeg)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn dims(data_b64: &str) -> (u32, u32) {
    let bytes = decode_b64(data_b64).unwrap();
    let img = image::load_from_memory(&bytes).unwrap();
    (img.width(), img.height())
}

// Frozen preflight expression from d103e8a62, before decode sharing.
fn baseline_needs_change(media_type: &str, data: &str, max_edge: u32) -> bool {
    data.len() > IMAGE_BASE64_BYTE_LIMIT
        || image_exceeds_edge(data, max_edge)
        || format_needs_fix(media_type, data)
}

#[test]
fn shared_decode_matches_frozen_preflight() {
    let fixtures = [
        encode_png(100, 100),
        encode_jpeg_b64(64, 64),
        bmp_b64(),
        "@@not base64@@".into(),
        "".into(),
        base64::engine::general_purpose::STANDARD.encode(b"unknown bytes"),
        format!(" \n{}\t", encode_png(32, 32)),
        "A".repeat(IMAGE_BASE64_BYTE_LIMIT + 1),
    ];
    for data in fixtures {
        for media in ["image/png", "IMAGE/PNG", "image/jpeg", "image/bmp"] {
            for edge in [1, 32, 2000, 8000] {
                assert_eq!(
                    baseline_needs_change(media, &data, edge),
                    data.len() > IMAGE_BASE64_BYTE_LIMIT
                        || decoded_image_needs_change(media, &data, edge),
                    "media={media}, edge={edge}, length={}",
                    data.len()
                );
            }
        }
    }
}

/// Run explicitly with --ignored --nocapture. Linux schedstat reports actual
/// CPU nanoseconds consumed by this test thread, excluding time descheduled.
#[test]
#[ignore]
#[cfg(target_os = "linux")]
fn image_preflight_cpu_probe() {
    fn cpu_ns() -> u64 {
        std::fs::read_to_string("/proc/thread-self/schedstat")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    let large = encode_noise_png(1400, 1400);
    let ordinary = encode_png(100, 100);
    for (name, data, iterations) in [
        ("large-in-limit", large.as_str(), 40),
        ("ordinary", ordinary.as_str(), 100_000),
        ("invalid", "@@not base64@@", 100_000),
    ] {
        for (label, check) in [
            (
                "baseline",
                baseline_needs_change as fn(&str, &str, u32) -> bool,
            ),
            ("shared", |media: &str, data: &str, edge| {
                data.len() > IMAGE_BASE64_BYTE_LIMIT
                    || decoded_image_needs_change(media, data, edge)
            }),
        ] {
            let start = cpu_ns();
            for _ in 0..iterations {
                std::hint::black_box(check("image/png", std::hint::black_box(data), 8000));
            }
            eprintln!(
                "image-preflight {name} {label}: iterations={iterations} cpu_ns={}",
                cpu_ns() - start
            );
        }
    }
}

#[test]
fn no_images_returns_none() {
    let messages = vec![Message::user("hello")];
    assert!(clamp_outbound_images(&messages).is_none());
}

#[test]
fn text_only_provider_history_replaces_images_before_request() {
    let mut message = image_message("encoded-image-data".to_string());
    message.content.push(ContentBlock::Text {
        text: "keep this text".to_string(),
        cache_control: None,
    });
    let messages = vec![message];

    let filtered = filter_unsupported_outbound_images(&messages, false)
        .expect("text-only requests containing images must be rewritten");

    assert!(filtered.iter().all(|message| {
        message
            .content
            .iter()
            .all(|block| !matches!(block, ContentBlock::Image { .. }))
    }));
    assert!(matches!(
        &filtered[0].content[0],
        ContentBlock::Text { text, .. }
            if text == "[Image omitted: this provider/model does not support image input; media_type=image/png]"
    ));
    assert!(matches!(
        &filtered[0].content[1],
        ContentBlock::Text { text, .. } if text == "keep this text"
    ));
    assert!(matches!(
        &messages[0].content[0],
        ContentBlock::Image { data, .. } if data == "encoded-image-data"
    ));
}

#[test]
fn image_capable_provider_history_is_not_rewritten() {
    let messages = vec![image_message("encoded-image-data".to_string())];

    assert!(filter_unsupported_outbound_images(&messages, true).is_none());
    assert!(matches!(
        &messages[0].content[0],
        ContentBlock::Image { data, .. } if data == "encoded-image-data"
    ));
}

#[test]
fn text_only_image_free_history_is_not_cloned() {
    let messages = vec![Message::user("hello")];
    assert!(filter_unsupported_outbound_images(&messages, false).is_none());
}

#[test]
fn within_limits_returns_none() {
    let messages = vec![image_message(encode_png(100, 100))];
    assert!(clamp_outbound_images(&messages).is_none());
}

#[test]
fn single_large_image_uses_few_image_limit() {
    // One image, larger than the many-image cap (2000) but under the
    // few-image cap (8000): must NOT be downscaled.
    let messages = vec![image_message(encode_png(3000, 1000))];
    assert!(clamp_outbound_images(&messages).is_none());
}

#[test]
fn many_images_clamp_to_2000() {
    // 21 images, each 2500px wide -> exceeds the many-image 2000px cap.
    let messages: Vec<Message> = (0..21)
        .map(|_| image_message(encode_png(2500, 1250)))
        .collect();
    let clamped = clamp_outbound_images(&messages).expect("should clamp many oversized images");
    for m in &clamped {
        if let ContentBlock::Image { data, .. } = &m.content[0] {
            let (w, h) = dims(data);
            assert!(w <= 2000 && h <= 2000, "image not clamped: {w}x{h}");
            // Aspect ratio preserved (2:1).
            assert_eq!(w, 2000);
            assert_eq!(h, 1000);
        }
    }
}

#[test]
fn few_images_clamp_to_8000() {
    let messages = vec![image_message(encode_png(9000, 3000))];
    let clamped = clamp_outbound_images(&messages).expect("should clamp oversized image");
    if let ContentBlock::Image { data, .. } = &clamped[0].content[0] {
        let (w, h) = dims(data);
        assert!(w <= 8000 && h <= 8000);
        assert_eq!(w, 8000);
        // 9000x3000 -> 8000 wide, height rounds to nearest.
        assert!((2666..=2667).contains(&h), "unexpected height {h}");
    }
}

#[test]
fn oversized_base64_image_is_reencoded_under_byte_cap() {
    // A 2000x2000 noise PNG stays well within the per-image *pixel* caps
    // but its base64 payload blows past the 10 MB per-image byte cap.
    let data = encode_noise_png(2000, 2000);
    assert!(
        data.len() > IMAGE_BASE64_BYTE_LIMIT,
        "test image base64 ({} bytes) should exceed the byte cap",
        data.len()
    );

    let messages = vec![image_message(data)];
    let clamped =
        clamp_outbound_images(&messages).expect("oversized base64 image should be clamped");
    match &clamped[0].content[0] {
        ContentBlock::Image { media_type, data } => {
            assert!(
                data.len() <= IMAGE_BASE64_BYTE_LIMIT,
                "clamped image base64 ({} bytes) must fit within the byte cap",
                data.len()
            );
            // Re-encoded as JPEG to hit the smaller payload.
            assert_eq!(media_type, "image/jpeg");
            // Still decodable and within pixel limits.
            let (w, h) = dims(data);
            assert!(w <= 2000 && h <= 2000, "unexpected dims {w}x{h}");
        }
        other => panic!("expected image block, got {other:?}"),
    }
}

#[test]
fn jpeg_bytes_mislabeled_as_png_are_relabeled() {
    // The exact production failure: JPEG payload declared as image/png.
    // Anthropic rejects this with a 400 unless we reconcile the label.
    let data = encode_jpeg_b64(64, 64);
    let messages = vec![image_message_with("image/png", data.clone())];
    let fixed = clamp_outbound_images(&messages).expect("mislabeled image should be corrected");
    match &fixed[0].content[0] {
        ContentBlock::Image {
            media_type,
            data: out,
        } => {
            assert_eq!(media_type, "image/jpeg", "label must match JPEG bytes");
            // Bytes are left untouched, only the label changes.
            assert_eq!(out, &data);
        }
        other => panic!("expected image block, got {other:?}"),
    }
}

#[test]
fn png_bytes_mislabeled_as_jpeg_are_relabeled() {
    let data = encode_png(64, 64);
    let messages = vec![image_message_with("image/jpeg", data.clone())];
    let fixed = clamp_outbound_images(&messages).expect("mislabeled image should be corrected");
    match &fixed[0].content[0] {
        ContentBlock::Image {
            media_type,
            data: out,
        } => {
            assert_eq!(media_type, "image/png");
            assert_eq!(out, &data);
        }
        other => panic!("expected image block, got {other:?}"),
    }
}

#[test]
fn correctly_labeled_image_is_not_touched() {
    let data = encode_jpeg_b64(64, 64);
    let messages = vec![image_message_with("image/jpeg", data)];
    assert!(
        clamp_outbound_images(&messages).is_none(),
        "correctly labeled small image must not trigger a clone"
    );
}

#[test]
fn media_type_match_is_case_insensitive() {
    let data = encode_png(32, 32);
    // Upper-case label for the same PNG bytes: must be treated as a match.
    let messages = vec![image_message_with("IMAGE/PNG", data)];
    assert!(
        clamp_outbound_images(&messages).is_none(),
        "case-insensitive label match must not be rewritten"
    );
}

#[test]
fn sniff_detects_common_formats() {
    assert_eq!(
        sniff_provider_media_type(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0]),
        Some("image/png")
    );
    assert_eq!(
        sniff_provider_media_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some("image/jpeg")
    );
    assert_eq!(sniff_provider_media_type(b"GIF89a....."), Some("image/gif"));
    assert_eq!(
        sniff_provider_media_type(b"RIFF\0\0\0\0WEBP...."),
        Some("image/webp")
    );
    assert_eq!(sniff_provider_media_type(b"not an image"), None);
}

fn bmp_b64() -> String {
    let img = RgbImage::from_pixel(4, 4, image::Rgb([200, 10, 10]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Bmp)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn tool_result_block(id: &str, content: &str) -> ContentBlock {
    ContentBlock::ToolResult {
        tool_use_id: id.to_string(),
        content: content.to_string(),
        is_error: None,
    }
}

/// #1712: a persisted `image/bmp` block must be converted before it reaches
/// the wire, which also recovers sessions already holding one.
#[test]
fn bmp_block_is_converted_to_png() {
    let messages = vec![image_message_with("image/bmp", bmp_b64())];
    let out = clamp_outbound_images(&messages).expect("bmp must be rewritten");
    let ContentBlock::Image { media_type, data } = &out[0].content[0] else {
        panic!("expected image block");
    };
    assert_eq!(media_type, "image/png");
    let bytes = decode_b64(data).unwrap();
    assert_eq!(sniff_provider_media_type(&bytes), Some("image/png"));
    assert_eq!(dims(data), (4, 4));
}

/// TIFF bytes behind a `.png` label must not go out as `image/png`.
#[test]
fn tiff_bytes_labelled_png_are_converted() {
    let img = RgbImage::from_pixel(3, 3, image::Rgb([1, 2, 3]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Tiff)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(out.into_inner());
    let messages = vec![image_message_with("image/png", data)];
    let out = clamp_outbound_images(&messages).expect("tiff must be rewritten");
    let ContentBlock::Image { media_type, data } = &out[0].content[0] else {
        panic!("expected image block");
    };
    assert_eq!(media_type, "image/png");
    assert_eq!(
        sniff_provider_media_type(&decode_b64(data).unwrap()),
        Some("image/png")
    );
}

/// An undecodable image inside a tool result becomes a note folded into
/// that result, keeping parallel tool results contiguous.
#[test]
fn undecodable_tool_image_folds_marker_into_tool_result() {
    let mut heic = vec![0, 0, 0, 24];
    heic.extend_from_slice(b"ftypheic");
    heic.extend_from_slice(&[0; 16]);
    let heic = base64::engine::general_purpose::STANDARD.encode(heic);
    let messages = vec![Message {
        role: Role::User,
        content: vec![
            tool_result_block("toolu_1", "Image: x.heic"),
            ContentBlock::Image {
                media_type: "image/heic".into(),
                data: heic,
            },
            ContentBlock::Text {
                text: format!("{TOOL_IMAGE_LABEL_PREFIX}x.heic]"),
                cache_control: None,
            },
            tool_result_block("toolu_2", "second"),
        ]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let out = clamp_outbound_images(&messages).expect("heic must be rewritten");
    let content = &out[0].content;
    assert_eq!(content.len(), 2, "tool results must stay contiguous");
    let ContentBlock::ToolResult { content: first, .. } = &content[0] else {
        panic!("expected tool result");
    };
    assert!(first.starts_with("Image: x.heic\n[Image omitted: image/heic HEIC"));
    assert!(first.contains(TOOL_IMAGE_LABEL_PREFIX));
    assert!(matches!(
        &content[1],
        ContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == "toolu_2"
    ));
}

#[test]
fn invalid_base64_image_is_omitted() {
    let messages = vec![image_message_with("image/png", "@@not base64@@".into())];
    let out = clamp_outbound_images(&messages).expect("must be rewritten");
    assert!(matches!(
        &out[0].content[0],
        ContentBlock::Text { text, .. } if text.starts_with("[Image omitted: image/png")
    ));
}
