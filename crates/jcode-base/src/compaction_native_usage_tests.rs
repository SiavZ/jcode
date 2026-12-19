// Purpose: Simulate usage-only native results and errors with an encrypted prior summary.
// Invariants: Record the native attempt before text fallback and keep existing history if safe replay fails.
// Outbound module/file tree:
// crates/jcode-base/src/compaction_native_usage_tests.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::compaction_budget_tests::settle_compaction;
use super::*;

struct NativeUsageProvider {
    accounting_attributions: Arc<std::sync::atomic::AtomicUsize>,
    encrypted: Option<&'static str>,
}

#[async_trait::async_trait]
impl Provider for NativeUsageProvider {
    fn context_window(&self) -> usize {
        128_000
    }

    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        unreachable!("fallback uses simple completion")
    }

    fn name(&self) -> &str {
        "mock-native"
    }

    fn model(&self) -> String {
        // generate_compaction_artifact asks for model attribution only at its
        // accounting boundaries, once for each separately billed attempt.
        self.accounting_attributions
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        "mock-model".to_string()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            accounting_attributions: self.accounting_attributions.clone(),
            encrypted: self.encrypted,
        })
    }

    async fn native_compact(
        &self,
        _messages: &[Message],
        _existing_summary_text: Option<&str>,
        _existing_openai_encrypted_content: Option<&str>,
    ) -> Result<jcode_provider_core::NativeCompactionResult> {
        Ok(jcode_provider_core::NativeCompactionResult {
            summary_text: None,
            openai_encrypted_content: self.encrypted.map(str::to_owned),
            usage: Some(jcode_provider_core::SimpleCompletionUsage {
                input_tokens: Some(120),
                output_tokens: Some(8),
                ..Default::default()
            }),
        })
    }

    async fn complete_simple_with_usage(
        &self,
        _prompt: &str,
        _system: &str,
    ) -> Result<(String, jcode_provider_core::SimpleCompletionUsage)> {
        assert_eq!(
            self.accounting_attributions
                .load(std::sync::atomic::Ordering::SeqCst),
            1,
            "native attempt must be accounted before starting fallback"
        );
        Ok((
            "fallback summary".to_string(),
            jcode_provider_core::SimpleCompletionUsage {
                input_tokens: Some(20),
                output_tokens: Some(4),
                ..Default::default()
            },
        ))
    }
}

#[tokio::test]
async fn usage_only_native_compaction_accounts_attempt_then_falls_back() {
    let attributions = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider = Arc::new(NativeUsageProvider {
        accounting_attributions: attributions.clone(),
        encrypted: None,
    });
    let result = generate_compaction_artifact(
        provider,
        vec![make_text_message(Role::User, "hello")],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.summary_text, "fallback summary");
    assert!(result.openai_encrypted_content.is_none());
    assert_eq!(attributions.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn native_failure_keeps_encrypted_only_history_and_new_messages() {
    let mut manager = CompactionManager::new().with_budget(1_000);
    let mut messages = vec![Message::user("earlier"); RECENT_TURNS_TO_KEEP + 1];
    let native = Arc::new(NativeUsageProvider {
        accounting_attributions: Default::default(),
        encrypted: Some("opaque-history"),
    });
    manager.seed_restored_messages_with(&messages);
    manager.update_observed_input_tokens(850);
    manager.force_compact_with(&messages, native).unwrap();
    settle_compaction(&mut manager, &messages).await;
    assert_eq!(manager.compacted_count(), 1);
    assert!(manager.take_compaction_event().is_some());

    messages.push(Message::user("new decision"));
    manager.notify_message_added();
    // This provider fails native compaction but would return a successful text summary.
    manager
        .force_compact_with(&messages, Arc::new(MockSummaryProvider))
        .unwrap();
    settle_compaction(&mut manager, &messages).await;
    assert!(manager.take_compaction_event().is_none());
    assert_eq!(manager.compacted_count(), 1);
    let active = manager.messages_for_api_with(&messages);
    assert!(
        matches!(&active[0].content[0], ContentBlock::OpenAICompaction { encrypted_content } if encrypted_content == "opaque-history")
    );
    assert_eq!(active.len(), messages.len());
    assert!(
        matches!(&active.last().unwrap().content[0], ContentBlock::Text { text, .. } if text == "new decision")
    );
}
