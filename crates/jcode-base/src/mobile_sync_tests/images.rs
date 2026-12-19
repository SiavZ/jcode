// Purpose: Exercise generated files, uploaded photos, image-only messages and image wire upgrades.
// Invariants: Exclude out-of-store paths, hidden and invalid images and enforce thumbnail and upload budgets.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: base64 [test]
// ├── external: image [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn generated_images_are_bounded_private_thumbnails() {
    use base64::Engine;
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    let root = home.path().join("generated-images");
    std::fs::create_dir(&root).unwrap();
    let image_path = root.join("generated.png");
    image::RgbImage::from_pixel(1500, 1200, image::Rgb([30, 80, 200]))
        .save(&image_path)
        .unwrap();
    let markdown = format!("![Generated image]({})", image_path.display());
    let images = generated_images(&format!("{markdown}\n{markdown}"));
    assert_eq!(
        images.len(),
        1,
        "duplicate references must not duplicate bytes"
    );
    assert_eq!(images[0].media_type, "image/jpeg");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&images[0].data)
        .unwrap();
    assert!(bytes.len() <= 256 * 1024);
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert!(decoded.width() <= 1024 && decoded.height() <= 1024);
    let outside = home.path().join("private.png");
    std::fs::copy(&image_path, &outside).unwrap();
    assert!(generated_images(&format!("![private]({})", outside.display())).is_empty());
    assert!(generated_images(&format!("![private]({}/../private.png)", root.display())).is_empty());
    #[cfg(unix)]
    {
        let link = root.join("escape.png");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(generated_images(&format!("![escape]({})", link.display())).is_empty());
    }
    assert!(generated_images(&format!("[not an image]({})", image_path.display())).is_empty());
    let mut session = Session::create_with_id("generated-test".into(), None, None);
    session.add_message(Role::User, vec![text_block(markdown.clone())]);
    session.add_message(Role::Assistant, vec![text_block(markdown)]);
    let messages = wire_messages(&session, 0);
    assert!(messages[0].images.is_empty());
    assert_eq!(messages[1].images.len(), 1);
}

fn attachment_block() -> ContentBlock {
    use base64::Engine;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(1400, 1100, image::Rgb([10, 80, 170]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    ContentBlock::Image {
        media_type: "image/png".into(),
        data: base64::engine::general_purpose::STANDARD.encode(bytes.into_inner()),
    }
}

#[test]
fn gif_and_webp_attachments_are_decoded_into_bounded_wire_thumbnails() {
    use base64::Engine;
    for (format, media_type) in [
        (image::ImageFormat::Gif, "image/gif"),
        (image::ImageFormat::WebP, "image/webp"),
    ] {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1400, 1100, image::Rgba([10, 80, 170, 255]))
            .write_to(&mut encoded, format)
            .unwrap();
        let encoded = encoded.into_inner();
        assert_eq!(image::guess_format(&encoded).unwrap(), format);
        let mut session = Session::create_with_id("encoded-attachments-test".into(), None, None);
        session.add_message(
            Role::User,
            vec![ContentBlock::Image {
                media_type: media_type.into(),
                data: base64::engine::general_purpose::STANDARD.encode(encoded),
            }],
        );
        let messages = wire_messages(&session, 0);
        assert_eq!(messages.len(), 1, "{media_type} image-only row disappeared");
        assert_eq!(messages[0].images.len(), 1, "{media_type} was discarded");
        let thumbnail = &messages[0].images[0];
        assert_eq!(thumbnail.media_type, "image/jpeg");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&thumbnail.data)
            .unwrap();
        assert!(bytes.len() <= 256 * 1024);
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Jpeg
        );
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1024, 805));
    }
}

#[test]
fn visible_user_tool_and_image_only_attachments_survive_wire_serialization() {
    use base64::Engine;
    let mut session = Session::create_with_id("attachments-test".into(), None, None);
    let image = attachment_block();
    session.add_message(
        Role::User,
        vec![image.clone(), text_block("My screenshot".into())],
    );
    session.add_message(Role::User, vec![image.clone()]);
    // This is the real tool_output_to_content_blocks persistence format.
    session.add_message(
        Role::User,
        vec![
            ContentBlock::ToolResult {
                tool_use_id: "read-photo".into(),
                content: "Loaded image".into(),
                is_error: None,
            },
            image.clone(),
        ],
    );
    session.add_message(Role::Assistant, vec![image]);
    let messages = wire_messages(&session, 0);
    assert_eq!(messages.len(), 4);
    assert_eq!(
        messages.iter().map(|m| m.role).collect::<Vec<_>>(),
        ["user", "user", "tool", "assistant"]
    );
    assert_eq!(messages[1].text, "");
    assert_eq!(messages[2].tool_results[0].tool_use_id, "read-photo");
    for (seq, message) in messages.iter().enumerate() {
        assert_eq!(message.seq, seq);
        assert_eq!(message.images.len(), 1);
        assert_eq!(message.images[0].media_type, "image/jpeg");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&message.images[0].data)
            .unwrap();
        assert!(bytes.len() <= 256 * 1024);
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert!(decoded.width() <= 1024 && decoded.height() <= 1024);
        let json = serde_json::to_value(message).unwrap();
        assert_eq!(json["images"][0]["media_type"], "image/jpeg");
    }
    assert_eq!(wire_messages(&session, 2).len(), 2);
}

#[test]
fn hidden_visual_context_and_invalid_attachments_are_not_uploaded() {
    let mut session = Session::create_with_id("hidden-attachments".into(), None, None);
    session.add_message(
        Role::User,
        vec![
            text_block(
                "  <system-reminder>\nGenerated image visual context</system-reminder>".into(),
            ),
            attachment_block(),
        ],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Image {
            media_type: "image/png".into(),
            data: "not base64".into(),
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Image {
            media_type: "image/png".into(),
            data: "aGVsbG8=".into(),
        }],
    );
    assert!(wire_messages(&session, 0).is_empty());
    let mut blocks = vec![attachment_block(); 5];
    assert_eq!(attached_images(&blocks).len(), 4);
    if let ContentBlock::Image { media_type, .. } = &mut blocks[0] {
        *media_type = "application/octet-stream".into();
    }
    assert!(attached_images(&blocks[..1]).is_empty());
}

#[test]
fn attachment_wire_upgrade_replays_previously_uploaded_sessions() {
    let mut session = Session::create_with_id("attachment-upgrade".into(), None, None);
    session.add_message(
        Role::User,
        vec![attachment_block(), text_block("Photo".into())],
    );
    let current = wire_messages(&session, 0);
    let progress = SessionProgress {
        wire_version: WIRE_VERSION - 1,
        uploaded: 1,
        fingerprint: Some(wire_fingerprint(&current, 1)),
        ..SessionProgress::default()
    };
    let (replayed, _) = incremental_messages(&session, &progress);
    assert_eq!(replayed, current);
    let progress = SessionProgress {
        wire_version: WIRE_VERSION,
        ..progress
    };
    assert!(incremental_messages(&session, &progress).0.is_empty());
}

#[test]
fn image_upload_chunks_obey_byte_budget() {
    let message = WireMessage {
        seq: 0,
        role: "assistant",
        text: "x".repeat(100_000),
        display_text: None,
        tool_calls: Vec::new(),
        tool_results: Vec::new(),
        images: vec![WireImage {
            media_type: "image/jpeg".into(),
            data: "A".repeat(1_398_104),
        }],
        created_at: None,
    };
    let messages = vec![message; 10];
    let chunks = message_chunks(&messages);
    assert!(chunks.len() > 1);
    assert_eq!(chunks.iter().map(|c| c.len()).sum::<usize>(), 10);
    for chunk in chunks {
        assert!(serde_json::to_vec(chunk).unwrap().len() < 4 * 1024 * 1024);
    }
}
