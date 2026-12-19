// Purpose: Exercise live cap changes, proactive floors and partial coverage of a long text prompt.
// Invariants: A zero cap leaves the model budget intact and unrepresented messages stay active.
// Outbound module/file tree:
// crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// └── crates/jcode-base/src/compaction_tests.rs
use super::*;

#[test]
fn max_context_tokens_caps_budget_from_large_window_models() {
    // A 1M-window model with the default 0.80 trigger lets a session reach
    // ~800k tokens per request before anything folds. The operator cap bounds
    // that regardless of what the provider advertises.
    let cfg = crate::config::CompactionConfig {
        max_context_tokens: 200_000,
        ..Default::default()
    };
    assert_eq!(CompactionManager::capped_budget(&cfg, 1_000_000), 200_000);
    // A model smaller than the cap keeps its own window.
    assert_eq!(CompactionManager::capped_budget(&cfg, 128_000), 128_000);
}

#[test]
fn max_context_tokens_zero_means_no_cap() {
    let cfg = crate::config::CompactionConfig::default();
    assert_eq!(CompactionManager::capped_budget(&cfg, 1_000_000), 1_000_000);
}

#[test]
fn proactive_floor_accepts_tokens_or_percentage() {
    let _lock = crate::storage::lock_test_env();
    let mut manager = CompactionManager::new().with_budget(1_000_000);
    manager.compaction_config = crate::config::CompactionConfig::default();
    manager.turns_since_last_compact = 10;
    manager.token_history = [100_000, 120_000, 149_999].into_iter().collect();
    manager.update_observed_input_tokens(149_999);
    assert!(manager.anti_signals_block(&[]));
    manager.update_observed_input_tokens(150_000);
    assert!(!manager.anti_signals_block(&[]));

    manager.compaction_config.proactive_floor_tokens = 0;
    assert!(manager.anti_signals_block(&[]));
    manager.update_observed_input_tokens(400_000);
    assert!(!manager.anti_signals_block(&[]));

    manager.compaction_config.proactive_floor_tokens = 150_000;
    manager.set_budget(200_000);
    manager.update_observed_input_tokens(79_999);
    assert!(manager.anti_signals_block(&[]));
    manager.update_observed_input_tokens(80_000);
    assert!(!manager.anti_signals_block(&[]));
}

#[test]
fn max_context_tokens_applies_at_construction_and_reloads_before_requests() {
    let _lock = crate::storage::lock_test_env();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            if let Some(home) = &self.0 {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    let mut cfg = crate::config::Config::default();
    cfg.compaction.max_context_tokens = 50_000;
    cfg.save().unwrap();
    let mut manager = CompactionManager::new();
    assert_eq!(manager.token_budget(), 50_000);
    manager.set_budget(1_000_000);
    assert_eq!(manager.token_budget(), 50_000);

    cfg.compaction.max_context_tokens = 10_000;
    cfg.save().unwrap();
    manager.ensure_context_fits(&[], Arc::new(MockSummaryProvider));
    assert_eq!(manager.token_budget(), 10_000);

    cfg.compaction.max_context_tokens = 80_000;
    cfg.save().unwrap();
    manager.set_budget(128_000);
    assert_eq!(manager.token_budget(), 80_000);

    cfg.compaction.max_context_tokens = 0;
    cfg.save().unwrap();
    manager.ensure_context_fits(&[], Arc::new(MockSummaryProvider));
    assert_eq!(manager.token_budget(), 128_000);

    // An override replaces the global ceiling, but never exceeds the model.
    cfg.compaction.max_context_tokens = 10_000;
    cfg.save().unwrap();
    manager.set_context_cap_override(Some(200_000));
    assert_eq!(manager.context_cap_override(), Some(200_000));
    assert_eq!(manager.token_budget(), 128_000);
    manager.set_budget(1_000_000);
    assert_eq!(manager.token_budget(), 200_000);
    cfg.compaction.max_context_tokens = 5_000;
    cfg.save().unwrap();
    manager.ensure_context_fits(&[], Arc::new(MockSummaryProvider));
    assert_eq!(manager.token_budget(), 200_000);
    manager.set_context_cap_override(Some(2_000));
    assert_eq!(manager.token_budget(), 2_000);
    manager.set_budget(1_000);
    assert_eq!(manager.token_budget(), 1_000);
    assert_eq!(manager.context_cap_override(), Some(2_000));
    manager.set_budget(128_000);
    manager.set_context_cap_override(Some(0));
    assert_eq!(manager.context_cap_override(), None);
    assert_eq!(manager.token_budget(), 5_000);
    manager.set_context_cap_override(Some(30_000));
    manager.set_context_cap_override(None);
    assert_eq!(manager.token_budget(), 5_000);
}

pub(super) async fn settle_compaction(manager: &mut CompactionManager, messages: &[Message]) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while manager.is_compacting() {
            tokio::task::yield_now().await;
            manager.check_and_apply_compaction_with(messages);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn text_compaction_keeps_the_unrepresented_suffix_active() {
    let mut messages = vec![
        Message::user(&format!("FIRST {}", "a".repeat(1_800))),
        Message::user(&format!("{} LAST", "b".repeat(1_800))),
    ];
    messages.extend(vec![Message::user("recent"); RECENT_TURNS_TO_KEEP]);
    for manual in [true, false] {
        let mut manager = CompactionManager::new().with_budget(1_000);
        for _ in &messages {
            manager.notify_message_added();
        }
        manager.update_observed_input_tokens(850);
        let provider = Arc::new(MockSummaryProvider);
        if manual {
            manager
                .force_compact_focused_with(&messages, provider, Some("focus".into()))
                .unwrap();
        } else {
            manager.maybe_start_compaction_with(&messages, provider);
        }
        assert_eq!(manager.pending_cutoff, 2);
        settle_compaction(&mut manager, &messages).await;
        assert_eq!(manager.compacted_count(), 1);
        let summary = manager.active_summary.as_ref().unwrap();
        assert_eq!(summary.covers_up_to_turn, 1);
        assert_eq!(summary.original_turn_count, 1);
        assert_eq!(
            manager.take_compaction_event().unwrap().messages_compacted,
            Some(1)
        );
        assert_eq!(
            manager.active_message_chars_with(&messages),
            messages[1..].iter().map(message_char_count).sum::<usize>()
        );
        let active = manager.messages_for_api_with(&messages);
        assert_eq!(active.len(), messages.len());
        assert!(
            matches!(&active[1].content[0], ContentBlock::Text { text, .. } if text.ends_with("LAST"))
        );
    }
    let transfer =
        build_transfer_compaction_state(Arc::new(MockSummaryProvider), messages, None).await;
    assert!(transfer.is_err());
}
