// Purpose: Compare persisted state and verify the API view and token savings after compaction.
// Invariants: Restore must preserve encrypted content, distinguish field changes and avoid resurrecting a covered prefix.
// Outbound module/file tree:
// crates/jcode-base/src/compaction/persistence_tests.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/active_char_estimate.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/recovery.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn test_hard_compact_reduces_api_payload_and_reports_saved_tokens() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..40 {
        messages.push(make_text_message(
            Role::User,
            &format!("turn {} {}", i, "payload ".repeat(80)),
        ));
        manager.notify_message_added();
    }

    let pre_api_messages = manager.messages_for_api_with(&messages);
    let pre_chars: usize = pre_api_messages.iter().map(message_char_count).sum();
    let pre_tokens = manager.effective_token_count_with(&messages);

    manager
        .hard_compact_with(&messages)
        .expect("hard compaction should recover oversized context");

    let post_api_messages = manager.messages_for_api_with(&messages);
    let post_chars: usize = post_api_messages.iter().map(message_char_count).sum();
    let post_tokens = manager.effective_token_count_with(&messages);
    let event = manager
        .take_compaction_event()
        .expect("hard compaction should publish an event");

    assert!(
        post_api_messages.len() < pre_api_messages.len(),
        "hard compaction should send fewer messages"
    );
    assert!(
        post_chars < pre_chars,
        "hard compaction should reduce outgoing payload chars: pre={pre_chars}, post={post_chars}"
    );
    assert!(
        post_tokens <= pre_tokens,
        "hard compaction must not increase effective tokens: pre={pre_tokens}, post={post_tokens}"
    );
    assert!(
        event.tokens_saved.unwrap_or(0) > 0,
        "event should attribute positive token savings: {event:?}"
    );
}

#[test]
fn test_invalid_compacted_count_does_not_resurrect_full_transcript_after_new_turn() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..30 {
        messages.push(make_text_message(
            Role::User,
            &format!("old turn {} {}", i, "x".repeat(120)),
        ));
        manager.notify_message_added();
    }

    manager.compacted_count = 500;
    manager.active_summary = Some(Summary {
        text: "# Existing summary".to_string(),
        openai_encrypted_content: None,
        covers_up_to_turn: 500,
        original_turn_count: 500,
    });
    manager.active_chars.invalidate();

    let before_new_turn = manager.messages_for_api_with(&messages);
    assert_eq!(before_new_turn.len(), 1);
    assert_eq!(manager.compacted_count(), messages.len());

    messages.push(make_text_message(Role::User, "new turn after restore"));
    manager.notify_message_added();

    let after_new_turn = manager.messages_for_api_with(&messages);
    assert_eq!(
        after_new_turn.len(),
        2,
        "request should contain summary plus only the new active turn"
    );
    match &after_new_turn[1].content[0] {
        ContentBlock::Text { text, .. } => assert_eq!(text, "new turn after restore"),
        _ => panic!("expected new active text turn"),
    }
}

// ── messages_for_api_with after compaction ──────────────────────

#[test]
fn test_messages_for_api_with_summary_prepended() {
    let mut manager = CompactionManager::new().with_budget(500);
    let mut messages = Vec::new();
    for i in 0..20 {
        messages.push(make_text_message(Role::User, &format!("turn {}", i)));
        manager.notify_message_added();
    }
    manager.update_observed_input_tokens(490);

    manager
        .hard_compact_with(&messages)
        .expect("should compact");

    let api_msgs = manager.messages_for_api_with(&messages);
    // First message should be the summary
    assert_eq!(api_msgs[0].role, Role::User);
    match &api_msgs[0].content[0] {
        ContentBlock::Text { text, .. } => {
            assert!(text.starts_with("## Previous Conversation Summary"));
        }
        _ => panic!("expected text"),
    }
    // Remaining should be recent turns from original messages
    assert!(api_msgs.len() < messages.len());
}

#[test]
fn test_persisted_state_round_trip_preserves_compacted_view() {
    let mut manager = CompactionManager::new().with_budget(500);
    let mut messages = Vec::new();
    for i in 0..20 {
        messages.push(make_text_message(
            Role::User,
            &format!("turn {} {}", i, "x".repeat(40)),
        ));
        manager.notify_message_added();
    }
    manager.update_observed_input_tokens(490);
    manager
        .hard_compact_with(&messages)
        .expect("should compact before persisting");

    let persisted = manager
        .persisted_state()
        .expect("compaction state should be exportable");
    let expected = manager.messages_for_api_with(&messages);

    let mut restored = CompactionManager::new().with_budget(500);
    restored.restore_persisted_state(&persisted, messages.len());
    let restored_msgs = restored.messages_for_api_with(&messages);

    assert_eq!(restored.compacted_count, persisted.compacted_count);
    assert_eq!(restored_msgs.len(), expected.len());
    match &restored_msgs[0].content[0] {
        ContentBlock::Text { text, .. } => {
            assert!(text.contains("Previous Conversation Summary"));
            assert!(text.contains("Emergency compaction"));
        }
        _ => panic!("expected restored summary block"),
    }
}

#[test]
fn persisted_state_restore_and_exports_share_encrypted_body() {
    let body: Arc<str> = "encrypted-body-".repeat(128 * 1024).into();
    let state = crate::session::StoredCompactionState {
        summary_text: "summary".into(),
        openai_encrypted_content: Some(body.clone()),
        covers_up_to_turn: 3,
        original_turn_count: 7,
        compacted_count: 2,
    };
    let before = serde_json::to_vec(&state).unwrap();
    let mut manager = CompactionManager::new();
    manager.restore_persisted_state(&state, 10);
    assert!(Arc::ptr_eq(
        &body,
        manager
            .active_summary
            .as_ref()
            .unwrap()
            .openai_encrypted_content
            .as_ref()
            .unwrap()
    ));
    let mut exported = manager.persisted_state().unwrap();
    let second_export = manager.persisted_state().unwrap();
    assert!(Arc::ptr_eq(
        &body,
        exported.openai_encrypted_content.as_ref().unwrap()
    ));
    assert!(Arc::ptr_eq(
        &body,
        second_export.openai_encrypted_content.as_ref().unwrap()
    ));
    assert_eq!(serde_json::to_vec(&exported).unwrap(), before);
    exported.summary_text.push_str(" changed");
    assert!(Arc::ptr_eq(
        &body,
        exported.openai_encrypted_content.as_ref().unwrap()
    ));
    exported.openai_encrypted_content = None;
    assert!(manager.persisted_state_matches(Some(&state)));
    assert_eq!(
        serde_json::to_vec(&manager.persisted_state().unwrap()).unwrap(),
        before
    );
}

#[test]
fn test_persisted_state_matches_is_exact_for_every_field_and_absence() {
    let mut manager = CompactionManager::new();
    assert!(manager.persisted_state_matches(None));
    let state = crate::session::StoredCompactionState {
        summary_text: "summary".into(),
        openai_encrypted_content: Some("encrypted".repeat(128 * 1024).into()),
        covers_up_to_turn: 3,
        original_turn_count: 7,
        compacted_count: 2,
    };
    assert!(!manager.persisted_state_matches(Some(&state)));
    manager.restore_persisted_state(&state, 10);
    assert!(!manager.persisted_state_matches(None));
    assert!(manager.persisted_state_matches(Some(&state)));
    let mut variants = vec![state.clone(); 6];
    variants[0].summary_text.push('!');
    variants[1].openai_encrypted_content = Some(
        format!(
            "{}!",
            variants[1].openai_encrypted_content.as_ref().unwrap()
        )
        .into(),
    );
    variants[2].openai_encrypted_content = None;
    variants[3].covers_up_to_turn += 1;
    variants[4].original_turn_count += 1;
    variants[5].compacted_count += 1;
    for candidate in variants.iter().chain(std::iter::once(&state)) {
        assert_eq!(
            manager.persisted_state_matches(Some(candidate)),
            manager.persisted_state().as_ref() == Some(candidate),
        );
    }
    // Restoration may clamp the compacted count. Compare the exported view,
    // not the original input or just the summary text.
    manager.restore_persisted_state(&state, 1);
    assert!(!manager.persisted_state_matches(Some(&state)));
    assert!(manager.persisted_state_matches(manager.persisted_state().as_ref()));
    let mut text_only = state;
    text_only.openai_encrypted_content = None;
    manager.restore_persisted_state(&text_only, 10);
    assert!(manager.persisted_state_matches(Some(&text_only)));
}

#[test]
#[ignore = "optional large-payload comparison timing probe, not RSS"]
fn persisted_state_comparison_probe() {
    let state = crate::session::StoredCompactionState {
        summary_text: "summary".into(),
        openai_encrypted_content: Some("encrypted".repeat(1024 * 1024).into()),
        covers_up_to_turn: 3,
        original_turn_count: 7,
        compacted_count: 2,
    };
    let mut manager = CompactionManager::new();
    manager.restore_persisted_state(&state, 10);
    let iterations = 128;
    let start = std::time::Instant::now();
    for _ in 0..iterations {
        assert_eq!(
            std::hint::black_box(manager.persisted_state()).as_ref(),
            Some(&state)
        );
    }
    let owned_us = start.elapsed().as_micros();
    let start = std::time::Instant::now();
    for _ in 0..iterations {
        assert!(manager.persisted_state_matches(Some(std::hint::black_box(&state))));
    }
    let borrowed_us = start.elapsed().as_micros();
    eprintln!(
        "payload_bytes={} comparisons={} owned_export_us={} borrowed_exact_us={}",
        state.openai_encrypted_content.as_ref().unwrap().len(),
        iterations,
        owned_us,
        borrowed_us
    );
}

// ── context_usage accuracy ──────────────────────────────────────

#[test]
fn test_context_usage_with_both_estimate_and_observed() {
    let _lock = crate::storage::lock_test_env();
    let mut manager = CompactionManager::new().with_budget(200_000);
    // Build messages totalling ~50k chars = ~12.5k token estimate
    let mut messages = Vec::new();
    for i in 0..50 {
        messages.push(make_text_message(
            Role::User,
            &format!("{} {}", i, "a".repeat(1000)),
        ));
        manager.notify_message_added();
    }

    // Without observed tokens, usage should be based on char estimate
    let usage_no_observed = manager.context_usage_with(&messages);
    assert!(
        usage_no_observed < 0.2,
        "char estimate should be low: {}",
        usage_no_observed
    );

    // With observed tokens at 160k, should use observed (higher) value
    manager.update_observed_input_tokens(160_000);
    let usage_with_observed = manager.context_usage_with(&messages);
    assert!(
        usage_with_observed >= 0.79,
        "should use observed tokens: {}",
        usage_with_observed
    );
}

#[test]
fn test_context_usage_after_compaction_resets_observed() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..20 {
        messages.push(make_text_message(
            Role::User,
            &format!("msg {} pad {}", i, "x".repeat(50)),
        ));
        manager.notify_message_added();
    }
    manager.update_observed_input_tokens(960);

    // Hard compact should reset observed_input_tokens
    manager
        .hard_compact_with(&messages)
        .expect("should compact");
    assert!(
        manager.observed_input_tokens.is_none(),
        "observed_input_tokens should be cleared after hard compact"
    );

    // After compaction, usage should be based on char estimate of remaining messages only
    let post_usage = manager.context_usage_with(&messages);
    // The remaining messages are small, so usage should be well below the critical threshold
    assert!(
        post_usage < CRITICAL_THRESHOLD,
        "post-compaction usage should be below critical: {}",
        post_usage
    );
}
