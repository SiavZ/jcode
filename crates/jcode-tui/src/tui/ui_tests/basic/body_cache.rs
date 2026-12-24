// Purpose: Check body cache lookup, eviction and incremental base choice, and hold the image fixtures the nested fragments share.
// Invariants: Cached widths, versions and Mermaid aspect profiles never mix, and only one oversized version per width stays hot.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/body_cache.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/anchored_images.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/incremental_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/cache_equivalence_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
#[test]
fn test_body_cache_state_keeps_multiple_width_entries() {
    let key_a = BodyCacheKey {
        width: 40,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let key_b = BodyCacheKey {
        width: 41,
        ..key_a.clone()
    };
    let different_latex = BodyCacheKey {
        latex_rendering: crate::config::LatexRenderingMode::Unicode,
        show_link_urls: false,
        ..key_a.clone()
    };

    let prepared_a = Arc::new(PreparedMessages {
        wrapped_lines: vec![Line::from("a")],
        wrapped_plain_lines: Arc::new(vec!["a".to_string()]),
        wrapped_copy_offsets: Arc::new(vec![0]),
        raw_plain_lines: Arc::new(Vec::new()),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    });
    let prepared_b = Arc::new(PreparedMessages {
        wrapped_lines: vec![Line::from("b")],
        wrapped_plain_lines: Arc::new(vec!["b".to_string()]),
        wrapped_copy_offsets: Arc::new(vec![0]),
        raw_plain_lines: Arc::new(Vec::new()),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    });

    let mut cache = BodyCacheState::default();
    cache.insert(key_a.clone(), prepared_a.clone(), 3, 0);
    cache.insert(key_b.clone(), prepared_b.clone(), 3, 0);

    let hit_a = cache
        .get_exact(&key_a)
        .expect("expected width 40 cache hit");
    let hit_b = cache
        .get_exact(&key_b)
        .expect("expected width 41 cache hit");

    assert!(Arc::ptr_eq(&hit_a, &prepared_a));
    assert!(Arc::ptr_eq(&hit_b, &prepared_b));
    assert_eq!(cache.entries.len(), 2);
    assert!(cache.get_exact(&different_latex).is_none());
    assert!(cache.best_incremental_base(&different_latex, 4).is_none());

    let compact_key = BodyCacheKey {
        compact_thinking: true,
        ..key_a.clone()
    };
    for oversized in [false, true] {
        let mut cache = BodyCacheState::default();
        cache.insert(key_a.clone(), prepared_a.clone(), 3, 0);
        if oversized {
            cache.oversized_entries = std::mem::take(&mut cache.entries);
        }
        assert!(cache.get_exact(&key_a).is_some());
        assert!(cache.best_incremental_base(&key_a, 4).is_some());
        assert!(cache.get_exact(&compact_key).is_none());
        assert!(cache.best_incremental_base(&compact_key, 4).is_none());
        assert!(cache.take_best_incremental_base(&compact_key).is_none());
        let link_urls_key = BodyCacheKey {
            show_link_urls: true,
            ..key_a.clone()
        };
        assert!(cache.get_exact(&link_urls_key).is_none());
        assert!(cache.best_incremental_base(&link_urls_key, 4).is_none());
        assert!(cache.take_best_incremental_base(&link_urls_key).is_none());
        assert!(cache.take_best_incremental_base(&key_a).is_some());
    }
}

#[test]
fn test_body_cache_state_does_not_reuse_a_different_mermaid_aspect_profile() {
    let key = BodyCacheKey {
        width: 80,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::None,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: Some(1500),
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let resized_key = BodyCacheKey {
        messages_version: 2,
        mermaid_aspect_bucket: Some(2500),
        ..key.clone()
    };
    let prepared = make_prepared_messages_with_content_bytes(128, "mermaid-profile-");

    let mut cache = BodyCacheState::default();
    cache.insert(key, prepared, 1, 0);

    assert!(cache.get_exact(&resized_key).is_none());
    assert!(cache.best_incremental_base(&resized_key, 2).is_none());
}

#[test]
fn test_body_cache_state_evicts_oldest_entries() {
    let mut cache = BodyCacheState::default();

    for idx in 0..(BODY_CACHE_MAX_ENTRIES + 2) {
        let key = BodyCacheKey {
            width: 40 + idx as u16,
            diff_mode: crate::config::DiffDisplayMode::Off,
            messages_version: 1,
            diagram_mode: crate::config::DiagramDisplayMode::Pinned,
            centered: false,
            compact_thinking: false,
            mermaid_aspect_bucket: None,
            pin_images: true,
            inline_images_visible: true,
            images_signature: (0, 0),
            expanded_images_version: 0,
            swarm_members_signature: 0,
            latex_rendering: crate::config::LatexRenderingMode::Image,
            show_link_urls: false,
            last_response_age_label: None,
        };
        let prepared = Arc::new(PreparedMessages {
            wrapped_lines: vec![Line::from(format!("{idx}"))],
            wrapped_plain_lines: Arc::new(vec![format!("{idx}")]),
            wrapped_copy_offsets: Arc::new(vec![0]),
            raw_plain_lines: Arc::new(Vec::new()),
            wrapped_line_map: Arc::new(Vec::new()),
            wrapped_user_indices: Vec::new(),
            wrapped_user_prompt_starts: Vec::new(),
            wrapped_user_prompt_ends: Vec::new(),
            user_prompt_texts: Vec::new(),
            image_regions: Vec::new(),
            edit_tool_ranges: Vec::new(),
            copy_targets: Vec::new(),
            message_boundaries: Vec::new(),
            mermaid_pending_epoch: None,
        });
        cache.insert(key, prepared, idx, 0);
    }

    assert_eq!(cache.entries.len(), BODY_CACHE_MAX_ENTRIES);
    assert!(
        cache.entries.iter().all(|entry| entry.key.width >= 42),
        "oldest widths should be evicted"
    );
}

#[test]
fn test_body_cache_state_accepts_large_single_entry_within_total_budget() {
    let key = BodyCacheKey {
        width: 120,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 99,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let prepared = make_prepared_messages_with_content_bytes(3 * 1024 * 1024, "body-large-");

    assert!(estimate_prepared_messages_bytes(&prepared) > 4 * 1024 * 1024);
    assert!(estimate_prepared_messages_bytes(&prepared) < BODY_CACHE_MAX_BYTES);

    let mut cache = BodyCacheState::default();
    cache.insert(key.clone(), prepared.clone(), 60, 0);

    let hit = cache
        .get_exact(&key)
        .expect("expected large body cache entry to be retained");
    assert!(Arc::ptr_eq(&hit, &prepared));
}

#[test]
fn test_body_cache_state_retains_oversized_hot_entry() {
    let key = BodyCacheKey {
        width: 140,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 120,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let prepared = make_oversized_prepared_messages("body-oversized-");

    assert!(estimate_prepared_messages_bytes(&prepared) > BODY_CACHE_MAX_BYTES);

    let mut cache = BodyCacheState::default();
    cache.insert(key.clone(), prepared.clone(), 120, 0);

    let hit = cache
        .get_exact(&key)
        .expect("expected oversized body cache entry to be retained as hot entry");
    assert!(Arc::ptr_eq(&hit, &prepared));
    assert!(cache.entries.is_empty());
    assert_eq!(cache.oversized_entries.len(), 1);
}

#[test]
fn test_body_cache_state_keeps_two_oversized_width_entries_hot() {
    let key_a = BodyCacheKey {
        width: 140,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 120,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let key_b = BodyCacheKey {
        width: 139,
        ..key_a.clone()
    };
    let prepared_a = make_oversized_prepared_messages("body-oversized-a-");
    let prepared_b = make_oversized_prepared_messages("body-oversized-b-");

    let mut cache = BodyCacheState::default();
    cache.insert(key_a.clone(), prepared_a.clone(), 120, 0);
    cache.insert(key_b.clone(), prepared_b.clone(), 120, 0);

    let hit_a = cache
        .get_exact(&key_a)
        .expect("expected first oversized body width to remain hot");
    let hit_b = cache
        .get_exact(&key_b)
        .expect("expected second oversized body width to remain hot");
    assert!(Arc::ptr_eq(&hit_a, &prepared_a));
    assert!(Arc::ptr_eq(&hit_b, &prepared_b));
    assert_eq!(cache.oversized_entries.len(), 2);
}

#[test]
fn test_body_cache_state_uses_oversized_hot_entry_as_incremental_base() {
    let key = BodyCacheKey {
        width: 140,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 120,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let prepared = make_oversized_prepared_messages("body-oversized-base-");

    assert!(estimate_prepared_messages_bytes(&prepared) > BODY_CACHE_MAX_BYTES);

    let mut cache = BodyCacheState::default();
    cache.insert(key.clone(), prepared.clone(), 120, 0);

    let base = cache
        .best_incremental_base(
            &BodyCacheKey {
                messages_version: 121,
                ..key.clone()
            },
            121,
        )
        .expect("expected oversized hot entry to remain eligible as incremental base");
    assert!(Arc::ptr_eq(&base.0, &prepared));
    assert_eq!(base.1, 120);
}

/// 1x1 transparent PNG used to exercise the real inline-image header parse.
const BODY_ANCHOR_TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn anchored_tool_image(tool_id: &str) -> crate::session::RenderedImage {
    crate::session::RenderedImage {
        history_message_index: None,
        media_type: "image/png".to_string(),
        data: BODY_ANCHOR_TINY_PNG_B64.to_string(),
        label: Some("shot.png".to_string()),
        source: crate::session::RenderedImageSource::ToolResult {
            tool_name: "read".to_string(),
        },
        anchor: Some(crate::session::RenderedImageAnchor::ToolCall {
            id: tool_id.to_string(),
        }),
    }
}

fn read_tool_call(tool_id: &str) -> crate::message::ToolCall {
    crate::message::ToolCall {
        id: tool_id.to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "shot.png"}),
        intent: None,
        thought_signature: None,
    }
}

/// Assert two prepared bodies are byte-for-byte equivalent across every
/// observable array. Used to prove prefix-reuse output matches a fresh full
/// build.
#[path = "cache_equivalence_tests.rs"]
mod cache_equivalence;
use cache_equivalence::assert_prepared_equivalent;

#[test]
fn test_body_cache_drops_superseded_message_versions() {
    let mut cache = BodyCacheState::default();
    let key_for = |width: u16, version: u64| BodyCacheKey {
        width,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: version,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let prepared = || {
        Arc::new(PreparedMessages {
            wrapped_lines: vec![Line::from("x")],
            wrapped_plain_lines: Arc::new(vec!["x".to_string()]),
            wrapped_copy_offsets: Arc::new(vec![0]),
            raw_plain_lines: Arc::new(Vec::new()),
            wrapped_line_map: Arc::new(Vec::new()),
            wrapped_user_indices: Vec::new(),
            wrapped_user_prompt_starts: Vec::new(),
            wrapped_user_prompt_ends: Vec::new(),
            user_prompt_texts: Vec::new(),
            image_regions: Vec::new(),
            edit_tool_ranges: Vec::new(),
            copy_targets: Vec::new(),
            message_boundaries: Vec::new(),
            mermaid_pending_epoch: None,
        })
    };
    for version in 1..=5 {
        cache.insert(key_for(80, version), prepared(), version as usize, 0);
    }
    // Other layouts are kept for fast width toggles.
    cache.insert(key_for(120, 3), prepared(), 3, 0);

    assert_eq!(cache.entries.len(), 2);
    assert!(cache.get_exact(&key_for(80, 5)).is_some());
    assert!(cache.get_exact(&key_for(120, 3)).is_some());
}

include!("body_cache/full_prep_cache.rs");
include!("body_cache/incremental_prepare.rs");
include!("body_cache/anchored_images.rs");
