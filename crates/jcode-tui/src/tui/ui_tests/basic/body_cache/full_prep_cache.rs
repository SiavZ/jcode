// Purpose: Check full preparation cache lookup, eviction, oversized entries and removal of superseded streaming frames.
// Invariants: Cached widths and Mermaid aspect profiles never mix, and the cache stays inside its entry and byte budgets.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/body_cache/full_prep_cache.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// └── external: ratatui [test]
#[test]
fn test_full_prep_cache_state_keeps_multiple_width_entries() {
    let key_a = FullPrepCacheKey {
        width: 40,
        height: 20,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: false,
        streaming_text_len: 0,
        streaming_text_hash: 0,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        inline_images_visible: true,
        last_response_age_label: None,
    };
    let key_b = FullPrepCacheKey {
        width: 39,
        ..key_a.clone()
    };
    let different_latex = FullPrepCacheKey {
        latex_rendering: crate::config::LatexRenderingMode::Unicode,
        show_link_urls: false,
        ..key_a.clone()
    };

    let prepared_a = make_prepared_chat_frame(Arc::new(PreparedMessages {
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
    }));
    let prepared_b = make_prepared_chat_frame(Arc::new(PreparedMessages {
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
    }));

    let mut cache = FullPrepCacheState::default();
    cache.insert(key_a.clone(), prepared_a.clone());
    cache.insert(key_b.clone(), prepared_b.clone());

    let hit_a = cache
        .get_exact(&key_a)
        .expect("expected width 40 full prep cache hit");
    let hit_b = cache
        .get_exact(&key_b)
        .expect("expected width 39 full prep cache hit");

    assert!(Arc::ptr_eq(&hit_a, &prepared_a));
    assert!(Arc::ptr_eq(&hit_b, &prepared_b));
    assert_eq!(cache.entries.len(), 2);
    assert!(cache.get_exact(&different_latex).is_none());

    let compact_key = FullPrepCacheKey {
        compact_thinking: true,
        ..key_a.clone()
    };
    for oversized in [false, true] {
        let mut cache = FullPrepCacheState::default();
        cache.insert(key_a.clone(), prepared_a.clone());
        if oversized {
            cache.oversized_entries = std::mem::take(&mut cache.entries);
        }
        assert!(cache.get_exact(&key_a).is_some());
        assert!(cache.get_exact(&compact_key).is_none());
        let link_urls_key = FullPrepCacheKey {
            show_link_urls: true,
            ..key_a.clone()
        };
        assert!(cache.get_exact(&link_urls_key).is_none());
        assert!(cache.get_exact(&key_a).is_some());
    }
}

#[test]
fn test_full_prep_cache_state_does_not_reuse_a_different_mermaid_aspect_profile() {
    let key = FullPrepCacheKey {
        width: 80,
        height: 30,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::None,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: Some(1500),
        is_processing: false,
        streaming_text_len: 0,
        streaming_text_hash: 0,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        inline_images_visible: true,
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let resized_key = FullPrepCacheKey {
        mermaid_aspect_bucket: Some(2500),
        ..key.clone()
    };
    let prepared = make_prepared_chat_frame_with_content_bytes(128, "mermaid-profile-");

    let mut cache = FullPrepCacheState::default();
    cache.insert(key, prepared);

    assert!(cache.get_exact(&resized_key).is_none());
}

#[test]
fn test_full_prep_cache_state_evicts_oldest_entries() {
    let mut cache = FullPrepCacheState::default();

    for idx in 0..(FULL_PREP_CACHE_MAX_ENTRIES + 2) {
        let key = FullPrepCacheKey {
            width: 40 + idx as u16,
            height: 20,
            diff_mode: crate::config::DiffDisplayMode::Off,
            messages_version: 1,
            diagram_mode: crate::config::DiagramDisplayMode::Pinned,
            centered: false,
            compact_thinking: false,
            mermaid_aspect_bucket: None,
            is_processing: false,
            streaming_text_len: 0,
            streaming_text_hash: 0,
            batch_progress_hash: 0,
            inline_images_signature: (0, 0),
            expanded_images_version: 0,
            swarm_members_signature: 0,
            latex_rendering: crate::config::LatexRenderingMode::Image,
            show_link_urls: false,
            inline_images_visible: true,
            last_response_age_label: None,
        };
        let prepared = make_prepared_chat_frame(Arc::new(PreparedMessages {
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
        }));
        cache.insert(key, prepared);
    }

    assert_eq!(cache.entries.len(), FULL_PREP_CACHE_MAX_ENTRIES);
    assert!(
        cache.entries.iter().all(|entry| entry.key.width >= 42),
        "oldest widths should be evicted"
    );
}

#[test]
fn test_full_prep_cache_state_accepts_large_single_entry_within_total_budget() {
    let key = FullPrepCacheKey {
        width: 120,
        height: 40,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 99,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: false,
        streaming_text_len: 0,
        streaming_text_hash: 0,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        inline_images_visible: true,
        last_response_age_label: None,
    };
    let prepared = make_prepared_chat_frame_with_content_bytes(3 * 1024 * 1024, "full-large-");

    assert!(estimate_prepared_chat_frame_bytes(&prepared) < FULL_PREP_CACHE_MAX_BYTES);

    let mut cache = FullPrepCacheState::default();
    cache.insert(key.clone(), prepared.clone());

    let hit = cache
        .get_exact(&key)
        .expect("expected large full prep cache entry to be retained");
    assert!(Arc::ptr_eq(&hit, &prepared));
}

#[test]
fn test_full_prep_cache_state_retains_oversized_hot_entry() {
    let key = FullPrepCacheKey {
        width: 140,
        height: 42,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 120,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: true,
        streaming_text_len: 4096,
        streaming_text_hash: 12345,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        inline_images_visible: true,
        last_response_age_label: None,
    };
    let prepared = make_oversized_prepared_chat_frame("full-oversized-");

    assert!(estimate_prepared_chat_frame_bytes(&prepared) > FULL_PREP_CACHE_MAX_BYTES);

    let mut cache = FullPrepCacheState::default();
    cache.insert(key.clone(), prepared.clone());

    let hit = cache
        .get_exact(&key)
        .expect("expected oversized full prep entry to be retained as hot entry");
    assert!(Arc::ptr_eq(&hit, &prepared));
    assert!(cache.entries.is_empty());
    assert_eq!(cache.oversized_entries.len(), 1);
}

#[test]
fn test_full_prep_cache_state_keeps_two_oversized_width_entries_hot() {
    let key_a = FullPrepCacheKey {
        width: 140,
        height: 42,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 120,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: true,
        streaming_text_len: 4096,
        streaming_text_hash: 12345,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        inline_images_visible: true,
        last_response_age_label: None,
    };
    let key_b = FullPrepCacheKey {
        width: 139,
        ..key_a.clone()
    };
    let prepared_a = make_oversized_prepared_chat_frame("full-oversized-a-");
    let prepared_b = make_oversized_prepared_chat_frame("full-oversized-b-");

    let mut cache = FullPrepCacheState::default();
    cache.insert(key_a.clone(), prepared_a.clone());
    cache.insert(key_b.clone(), prepared_b.clone());

    let hit_a = cache
        .get_exact(&key_a)
        .expect("expected first oversized full-prep width to remain hot");
    let hit_b = cache
        .get_exact(&key_b)
        .expect("expected second oversized full-prep width to remain hot");
    assert!(Arc::ptr_eq(&hit_a, &prepared_a));
    assert!(Arc::ptr_eq(&hit_b, &prepared_b));
    assert_eq!(cache.oversized_entries.len(), 2);
}

/// Frames keyed on partial streaming text can never be hit again (the stream
/// only grows and the end of the turn bumps `messages_version`), so a new
/// insert must not keep them pinned. Settled frames stay cached.
#[test]
fn test_full_prep_cache_drops_superseded_streaming_frames() {
    let mut cache = FullPrepCacheState::default();
    let key_for = |streaming_text_len: usize, width: u16| FullPrepCacheKey {
        width,
        height: 20,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: streaming_text_len > 0,
        streaming_text_len,
        streaming_text_hash: streaming_text_len as u64,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        inline_images_visible: true,
        last_response_age_label: None,
    };
    let prepared = || {
        make_prepared_chat_frame(Arc::new(PreparedMessages {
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
        }))
    };

    cache.insert(key_for(0, 80), prepared());
    cache.insert(key_for(10, 80), prepared());
    cache.insert(key_for(20, 80), prepared());

    assert!(
        cache.get_exact(&key_for(0, 80)).is_some(),
        "settled frame kept"
    );
    assert!(
        cache.get_exact(&key_for(10, 80)).is_none(),
        "stale stream frame dropped"
    );
    assert!(
        cache.get_exact(&key_for(20, 80)).is_some(),
        "newest stream frame kept"
    );
}
