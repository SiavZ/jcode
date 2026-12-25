use super::*;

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

/// Leaves room for 4,000 characters of summary request. Records every request.
#[derive(Clone, Default)]
struct SmallWindowProvider(Arc<std::sync::Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl Provider for SmallWindowProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        unreachable!("compaction uses simple completion")
    }

    fn name(&self) -> &str {
        "small-window"
    }

    fn context_window(&self) -> usize {
        5_000
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    async fn complete_simple_with_usage(
        &self,
        prompt: &str,
        _system: &str,
    ) -> Result<(String, jcode_provider_core::SimpleCompletionUsage)> {
        assert!(prompt.len() <= 4_000);
        self.0.lock().unwrap().push(prompt.to_string());
        Ok(("summary".to_string(), Default::default()))
    }
}

#[test]
fn messages_that_do_not_fit_the_summary_request_are_not_dropped() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();

    let mut messages = vec![
        make_text_message(Role::User, &format!("FIRST {}", "a".repeat(1_800))),
        make_text_message(Role::User, &format!("{} LAST", "b".repeat(1_800))),
    ];
    messages.extend(vec![
        make_text_message(Role::User, "recent");
        RECENT_TURNS_TO_KEEP
    ]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut manager = CompactionManager::new().with_budget(1_000);
        for _ in &messages {
            manager.notify_message_added();
        }
        manager.update_observed_input_tokens(850);
        let provider = SmallWindowProvider::default();
        manager
            .force_compact_with(&messages, Arc::new(provider.clone()))
            .unwrap();
        assert_eq!(manager.pending_cutoff, 2);
        while manager.is_compacting() {
            tokio::task::yield_now().await;
            manager.check_and_apply_compaction_with(&messages);
        }
        assert!(!provider.0.lock().unwrap()[0].contains("LAST"));
        assert_eq!(manager.compacted_count, 1);
        let active = manager.active_messages(&messages);
        assert_eq!(active.len(), messages.len() - 1);
        assert!(matches!(
            &active[0].content[0],
            ContentBlock::Text { text, .. } if text.ends_with("LAST")
        ));

        // A transfer hands over only the summary, so every message must reach it.
        let provider = SmallWindowProvider::default();
        let state =
            build_transfer_compaction_state(Arc::new(provider.clone()), messages.clone(), None)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(state.covers_up_to_turn, messages.len());
        let requests = provider.0.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("FIRST"));
        assert!(requests[1].contains("## Previous Summary") && requests[1].contains("LAST"));
    });
}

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
