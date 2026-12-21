// Purpose: Drive the context guard with mock completions, stale results and refusal responses.
// Invariants: Aborted or refused summaries cannot advance the boundary or discard the live conversation.
// Outbound module/file tree:
// crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/image_history_tests.rs
// ├── crates/jcode-base/src/compaction/persistence_tests.rs
// ├── crates/jcode-base/src/compaction/recovery.rs
// ├── crates/jcode-base/src/compaction/recovery_tests.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// ├── crates/jcode-base/src/compaction_tests_additional_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/persistence_tests.rs
// ├── crates/jcode-base/src/compaction/recovery_tests.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// └── crates/jcode-base/src/compaction_tests_additional_tests.rs
use super::*;
use crate::provider::{EventStream, Provider};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "compaction/image_history_tests.rs"]
mod image_history;

struct MockSummaryProvider;

#[async_trait::async_trait]
impl Provider for MockSummaryProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Ok(Box::pin(futures::stream::empty()))
    }

    fn name(&self) -> &str {
        "mock-summary"
    }

    fn context_window(&self) -> usize {
        2_000 // Half the window leaves 4,000 prompt bytes after the output reservation.
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(MockSummaryProvider)
    }

    async fn complete_simple(&self, prompt: &str, _system: &str) -> Result<String> {
        assert!(prompt.len() <= 4_000);
        Ok(format!("summary({} chars)", prompt.len()))
    }

    async fn complete_simple_with_usage(
        &self,
        prompt: &str,
        system: &str,
    ) -> Result<(String, jcode_provider_core::SimpleCompletionUsage)> {
        Ok((
            self.complete_simple(prompt, system).await?,
            jcode_provider_core::SimpleCompletionUsage::default(),
        ))
    }
}

fn make_text_message(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

// ── ensure_context_fits tests ──────────────────────────────

/// Regression: a hard compact that runs while a background (reactive)
/// compaction is in flight must abort the background task and discard its
/// stale `pending_cutoff`. Otherwise, when the background task completes,
/// `check_and_apply_compaction_with` adds the stale cutoff on top of the
/// already-advanced `compacted_count`, double-compacting and wiping out all
/// live messages (observed as "kept 0 recent messages").
#[tokio::test]
async fn test_hard_compact_aborts_inflight_background_compaction() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..30 {
        messages.push(make_text_message(
            Role::User,
            &format!("turn {} content {}", i, "z".repeat(60)),
        ));
        manager.notify_message_added();
    }

    // Start a background reactive compaction (85% usage, below critical).
    manager.update_observed_input_tokens(850);
    let provider: Arc<dyn Provider> = Arc::new(MockSummaryProvider);
    manager.maybe_start_compaction_with(&messages, provider);
    assert!(
        manager.is_compacting(),
        "background compaction should be in flight"
    );
    let inflight_cutoff = manager.pending_cutoff;
    assert!(inflight_cutoff > 0, "background task should have a cutoff");

    // Now pressure spikes to critical and we hard-compact synchronously while
    // the background task is still pending.
    let dropped = manager
        .hard_compact_with(&messages)
        .expect("hard compact should succeed");
    assert!(dropped > 0);

    // The in-flight background compaction must have been aborted/discarded.
    assert!(
        !manager.is_compacting(),
        "hard compact must abort the in-flight background compaction"
    );
    assert_eq!(
        manager.pending_cutoff, 0,
        "stale pending_cutoff must be reset"
    );

    let compacted_after_hard = manager.compacted_count;

    // Simulate the (now-aborted) background task completion path. With the fix
    // there is no pending task, so this is a no-op and must NOT advance
    // compacted_count again.
    manager.check_and_apply_compaction_with(&messages);
    assert_eq!(
        manager.compacted_count, compacted_after_hard,
        "completing after abort must not double-advance compacted_count"
    );

    // Live messages must survive: active_messages_count stays positive.
    assert!(
        manager.active_messages_count() > 0,
        "must keep recent messages live, not wipe everything to 0"
    );
    let active = manager.active_messages(&messages);
    assert!(
        !active.is_empty(),
        "active message slice must not be empty after hard compact"
    );
}

/// Defense-in-depth: if `compacted_count` advances while a background
/// compaction is in flight (so its `pending_cutoff` becomes stale), applying
/// the completed result must NOT over-advance `compacted_count` and wipe the
/// live tail. The stale result should be discarded instead.
#[tokio::test]
async fn test_stale_background_result_discarded_when_context_shrinks() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..30 {
        messages.push(make_text_message(
            Role::User,
            &format!("turn {} content {}", i, "q".repeat(60)),
        ));
        manager.notify_message_added();
    }

    manager.update_observed_input_tokens(850);
    let provider: Arc<dyn Provider> = Arc::new(MockSummaryProvider);
    manager.maybe_start_compaction_with(&messages, provider);
    assert!(manager.is_compacting());
    let pending = manager.pending_cutoff;
    assert!(pending > 0);

    // Simulate an interleaving mutation that advances compacted_count out from
    // under the in-flight task (e.g. a hard compact via a different path),
    // leaving only a small active tail.
    manager.compacted_count = messages.len() - 3;

    // Drain the background task to completion, then apply.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        manager.check_and_apply_compaction_with(&messages);
        if !manager.is_compacting() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!manager.is_compacting(), "task should have been drained");

    // The stale result must have been discarded: compacted_count stays where
    // the interleaving mutation left it, and the live tail survives.
    assert_eq!(
        manager.compacted_count,
        messages.len() - 3,
        "stale pending_cutoff must not advance compacted_count further"
    );
    assert!(
        manager.active_messages(&messages).len() >= 3,
        "live tail must survive a discarded stale compaction"
    );
    assert_eq!(manager.pending_cutoff, 0, "pending_cutoff must be reset");
}

#[tokio::test]
async fn test_guard_at_95_triggers_hard_compact() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..20 {
        messages.push(make_text_message(
            Role::User,
            &format!("message {} with padding {}", i, "x".repeat(50)),
        ));
        manager.notify_message_added();
    }
    // 96% usage — above critical threshold
    manager.update_observed_input_tokens(960);

    let provider: Arc<dyn Provider> = Arc::new(MockSummaryProvider);
    let action = manager.ensure_context_fits(&messages, provider);
    assert!(
        matches!(action, CompactionAction::HardCompacted(_)),
        "SHOULD hard-compact at 96%"
    );
    assert!(
        manager.compacted_count > 0,
        "compacted_count should increase after hard compact"
    );
    assert!(
        manager.active_summary.is_some(),
        "should have an emergency summary"
    );
}

#[tokio::test]
async fn test_guard_at_100_percent_drops_messages() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = Vec::new();
    for i in 0..30 {
        messages.push(make_text_message(
            Role::User,
            &format!("turn {} content {}", i, "y".repeat(80)),
        ));
        manager.notify_message_added();
    }
    // Over 100% — simulates the exact bug scenario
    manager.update_observed_input_tokens(1_050);

    let provider: Arc<dyn Provider> = Arc::new(MockSummaryProvider);
    let action = manager.ensure_context_fits(&messages, provider);
    assert!(
        matches!(action, CompactionAction::HardCompacted(_)),
        "MUST hard-compact when over 100%"
    );

    let api_messages = manager.messages_for_api_with(&messages);
    assert!(
        api_messages.len() < messages.len(),
        "API messages should be fewer after hard compact"
    );
    // First message should be the emergency summary
    match &api_messages[0].content[0] {
        ContentBlock::Text { text, .. } => {
            assert!(text.contains("Previous Conversation Summary"));
            assert!(text.contains("Emergency compaction"));
        }
        _ => panic!("expected text summary block"),
    }
}

#[path = "compaction_budget_tests.rs"]
mod compaction_budget_tests;

#[path = "compaction_native_usage_tests.rs"]
mod native_usage;

#[test]
fn compaction_summary_rejects_refusals_and_empty_text_issue_2089() {
    for bad in [
        "",
        "   ",
        "I'm sorry, but I cannot assist with that request.",
        "I\u{2019}m sorry, but I can\u{2019}t help with that.",
        "I can't assist with that.",
    ] {
        assert!(
            validate_compaction_summary(bad.to_string()).is_err(),
            "{bad:?}"
        );
    }
    let real = "## Task\nThe user is fixing compaction. Earlier the assistant said \"I can't help with that\" about a deploy, then continued. ".repeat(4);
    assert!(validate_compaction_summary(real).is_ok());
}

struct RefusingSummaryProvider;

#[async_trait::async_trait]
impl Provider for RefusingSummaryProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Ok(Box::pin(futures::stream::iter(vec![
            Ok(crate::message::StreamEvent::TextDelta(
                "I'm sorry, but I cannot assist with that request.".into(),
            )),
            Ok(crate::message::StreamEvent::MessageEnd {
                stop_reason: Some("content_filter".into()),
            }),
        ])))
    }

    fn name(&self) -> &str {
        "refusing"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(RefusingSummaryProvider)
    }
}

#[tokio::test]
async fn refused_compaction_keeps_original_messages_issue_2089() {
    let messages: Vec<Message> = (0..28)
        .map(|i| {
            make_text_message(
                if i % 2 == 0 {
                    Role::User
                } else {
                    Role::Assistant
                },
                &format!("turn {i}"),
            )
        })
        .collect();
    let provider = Arc::new(RefusingSummaryProvider);
    let err = generate_compaction_artifact(provider, messages.clone(), None, None)
        .await
        .err()
        .expect("refused summary must fail");
    assert!(format!("{err:#}").contains("guardrail"), "{err:#}");

    let mut manager = CompactionManager::new().with_budget(1_000);
    manager.seed_restored_messages(messages.len());
    manager.update_observed_input_tokens(10_000);
    let _ = manager.force_compact_with(&messages, Arc::new(RefusingSummaryProvider));
    let deadline = Instant::now() + Duration::from_secs(5);
    while manager.is_compacting() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
        manager.check_and_apply_compaction_with(&messages);
    }
    assert_eq!(manager.compacted_count(), 0);
    assert_eq!(manager.summary_chars(), 0);
}

#[path = "compaction_tests_additional_tests.rs"]
mod additional_test_new_manager;

#[tokio::test]
async fn context_cap_is_soft_and_hard_compact_waits_for_model_window() {
    let mut manager = CompactionManager::new().with_budget(10_000);
    manager.set_context_cap_override(Some(1_000));
    assert_eq!(manager.token_budget(), 1_000);
    let mut messages = Vec::new();
    for i in 0..20 {
        messages.push(make_text_message(
            Role::User,
            &format!("message {} with padding {}", i, "x".repeat(50)),
        ));
        manager.notify_message_added();
    }
    let provider: Arc<dyn Provider> = Arc::new(MockSummaryProvider);

    // Past the 1K cap but far below the 10K model window: background only.
    manager.update_observed_input_tokens(990);
    let action = manager.ensure_context_fits(&messages, provider.clone());
    assert!(
        !matches!(action, CompactionAction::HardCompacted(_)),
        "a soft cap must not trigger emergency compaction"
    );
    assert_eq!(
        manager.compacted_count, 0,
        "no history dropped below the model window"
    );

    // Near the real model window: synchronous hard compact. Fresh manager so
    // the background task started above does not make this wait for it.
    let mut manager = CompactionManager::new().with_budget(10_000);
    manager.set_context_cap_override(Some(1_000));
    for _ in &messages {
        manager.notify_message_added();
    }
    manager.update_observed_input_tokens(9_700);
    let action = manager.ensure_context_fits(&messages, provider);
    assert!(matches!(action, CompactionAction::HardCompacted(_)));
}

#[test]
fn estimate_calibrates_from_observed_and_survives_reset_of_observed() {
    let manager = CompactionManager::new().with_budget(200_000);
    let mut manager = manager;
    let messages: Vec<Message> = (0..10)
        .map(|i| make_text_message(Role::User, &format!("{i} {}", "z".repeat(40_000))))
        .collect();
    let raw = manager.token_estimate_with(&messages);
    manager.update_observed_input_tokens((raw * 2) as u64);
    assert_eq!(manager.effective_token_count_with(&messages), raw * 2);
    // Compaction clears observed tokens; the estimate must stay honest.
    manager.observed_input_tokens = None;
    let calibrated = manager.token_estimate_with(&messages);
    assert!(
        calibrated >= raw * 19 / 10,
        "calibrated {calibrated} vs raw {raw}"
    );
}

#[path = "compaction/persistence_tests.rs"]
mod persistence_tests;
#[path = "compaction/recovery_tests.rs"]
mod recovery_tests;
