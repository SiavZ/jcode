// Purpose: Check copy-on-write sharing, cached lengths and hashes against the legacy bytes.
// Invariants: A mutation detaches the copy and clears its cached measurements.
// Outbound module/file tree:
// crates/jcode-message-types/src/shared_content/tests.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/shared_content.rs
// ├── external: chrono [test]
// └── external: serde_json [test]
use super::*;

fn payload() -> SharedContent {
    vec![ContentBlock::ToolResult {
        tool_use_id: "tool-1".into(),
        content: "retained result 🦀".repeat(1024),
        is_error: Some(false),
    }]
    .into()
}

#[test]
fn weak_content_shares_only_identical_values_and_does_not_pin_blocks() {
    let original = payload();
    let weak = original.downgrade();
    let mut copy = payload();
    assert!(weak.share_if_identical(&mut copy));
    assert!(original.shares_storage_with(&copy));
    copy.clear();
    assert!(!weak.share_if_identical(&mut copy));
    assert_eq!(original.len(), 1);
    drop(original);
    assert!(!weak.is_live());
    assert!(!weak.share_if_identical(&mut payload()));
}

#[test]
fn weak_content_preserves_opaque_json_including_signed_zero() {
    let make = |value: f64| {
        SharedContent::from(vec![ContentBlock::ProviderNative {
            provider: "test".into(),
            item: serde_json::json!({"values": [value]}),
        }])
    };
    let original = make(-0.0);
    let mut edited = make(0.0);
    let expected = serde_json::to_vec(&edited).unwrap();
    assert!(!original.downgrade().share_if_identical(&mut edited));
    assert_eq!(serde_json::to_vec(&edited).unwrap(), expected);
    assert!(original.downgrade().share_if_identical(&mut make(-0.0)));
}

#[test]
fn cached_sizes_and_hashes_detach_on_all_mutation_paths() {
    let original = payload();
    let expected = serde_json::to_vec(&original).unwrap().len();
    assert_eq!(original.serialized_json_bytes(), expected);
    let mut clone = original.clone();
    assert!(Arc::ptr_eq(&original.0, &clone.0));
    assert_eq!(clone.cached_message_hash(b"meta", || 7), 7);
    assert_eq!(
        original.cached_message_hash(b"meta", || panic!("cache miss")),
        7
    );
    assert_eq!(original.cached_message_hash(b"changed", || 9), 9);
    if let ContentBlock::ToolResult { content, .. } = &mut clone[0] {
        content.push_str("changed");
    }
    assert!(!Arc::ptr_eq(&original.0, &clone.0));
    assert_eq!(original.serialized_json_bytes(), expected);
    assert_eq!(
        clone.serialized_json_bytes(),
        serde_json::to_vec(&clone).unwrap().len()
    );
    assert_eq!(clone.cached_message_hash(b"changed", || 11), 11);

    clone.extend(Vec::<ContentBlock>::new());
    assert!(clone.0.metrics.json_bytes.get().is_none());
    let _ = clone.serialized_json_bytes();
    let _ = clone.as_mut();
    assert!(clone.0.metrics.json_bytes.get().is_none());
    let _ = clone.serialized_json_bytes();
    for block in &mut clone {
        if let ContentBlock::ToolResult { content, .. } = block {
            content.clear();
        }
    }
    assert_eq!(
        clone.serialized_json_bytes(),
        serde_json::to_vec(&clone).unwrap().len()
    );
}

#[test]
fn message_hash_and_size_match_legacy_bytes_across_metadata_and_edits() {
    use crate::{Message, Role, stable_hash_bytes, stable_message_hash};
    let mut message = Message {
        role: Role::Assistant,
        content: payload(),
        timestamp: None,
        tool_duration_ms: None,
    };
    for step in 0..5 {
        let reference = serde_json::to_vec(&message).unwrap();
        assert_eq!(stable_message_hash(&message), stable_hash_bytes(&reference));
        assert_eq!(message.serialized_json_bytes(), reference.len());
        assert_eq!(
            stable_message_hash(&message.clone()),
            stable_hash_bytes(&reference)
        );
        match step {
            0 => message.role = Role::User,
            1 => message.timestamp = Some(chrono::DateTime::from_timestamp(1234, 0).unwrap()),
            2 => message.tool_duration_ms = Some(999),
            3 => message.content.clear(),
            _ => {}
        }
    }
    assert_eq!(
        crate::extend_stable_hash(12, 34),
        stable_hash_bytes(&[12_u64.to_le_bytes(), 34_u64.to_le_bytes()].concat())
    );
}

#[test]
#[ignore = "comparative immutable-content benchmark, run with --ignored --nocapture"]
fn benchmark_repeated_message_hash_and_size() {
    use crate::{Message, Role, stable_hash_bytes, stable_message_hash};
    use std::hint::black_box;
    use std::time::Instant;
    let message = Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "benchmark".into(),
            content: "escaped\n\"界".repeat(32_768),
            is_error: Some(false),
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let expected = stable_hash_bytes(&serde_json::to_vec(&message).unwrap());
    assert_eq!(stable_message_hash(&message), expected);
    let iterations = 20;
    let start = Instant::now();
    for _ in 0..iterations {
        let bytes = serde_json::to_vec(black_box(&message)).unwrap();
        black_box(stable_hash_bytes(&bytes));
        black_box(serde_json::to_vec(black_box(&message)).unwrap().len());
    }
    let uncached = start.elapsed();
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(stable_message_hash(black_box(&message)));
        black_box(message.serialized_json_bytes());
    }
    let cached = start.elapsed();
    eprintln!(
        "immutable message metrics: iterations={iterations} uncached={uncached:?} cached={cached:?} ratio={:.2}x",
        uncached.as_secs_f64() / cached.as_secs_f64()
    );
}

#[test]
fn clone_shares_payload_until_mutation() {
    let original = payload();
    let mut copy = original.clone();
    assert!(original.shares_storage_with(&copy));
    let expected = serde_json::to_string(&original).unwrap();
    if let ContentBlock::ToolResult { content, .. } = &mut copy[0] {
        content.push_str(" independently edited");
    }
    assert!(!original.shares_storage_with(&copy));
    assert_eq!(serde_json::to_string(&original).unwrap(), expected);
    assert_ne!(serde_json::to_string(&copy).unwrap(), expected);
}

#[test]
fn serde_matches_legacy_vector_bytes() {
    let shared = payload();
    let json = serde_json::to_string(&shared).unwrap();
    assert_eq!(json, serde_json::to_string(shared.as_slice()).unwrap());
    let loaded: SharedContent = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&loaded).unwrap(), json);
}

#[test]
fn legacy_video_in_image_slot_is_repaired_before_sharing() {
    let mut wire = serde_json::json!([
        {"type":"image", "media_type":"image/png", "data":"still"},
        {"type":"image", "media_type":"video/mp4", "data":"clip"},
        {"type":"text", "text":"[video 2]"},
        {"type":"video", "media_type":"video/webm", "data":"other"}
    ]);
    let loaded: SharedContent = serde_json::from_value(wire.clone()).unwrap();
    assert!(matches!(&loaded[1], ContentBlock::Video { data, .. } if data == "clip"));
    wire[1]["type"] = "video".into();
    assert_eq!(serde_json::to_value(&loaded).unwrap(), wire);
    assert_eq!(
        loaded.serialized_json_bytes(),
        serde_json::to_vec(&wire).unwrap().len()
    );
}

#[test]
fn uniquely_owned_into_vec_reuses_vector_allocation() {
    let shared = payload();
    let original_pointer = shared.as_ptr();
    let owned = shared.into_vec();
    assert_eq!(owned.as_ptr(), original_pointer);
}

#[test]
fn owned_iteration_preserves_other_snapshots() {
    let original = payload();
    let copy = original.clone();
    let blocks: Vec<_> = copy.into_iter().collect();
    assert_eq!(
        serde_json::to_string(&blocks).unwrap(),
        serde_json::to_string(&original).unwrap()
    );
    let mut detached = original.clone();
    detached.clear();
    assert_eq!(original.len(), 1);
    assert!(detached.is_empty());
}
