// Purpose: Verify mpsc streaming turns preserve signatures, emit keepalives and native compaction events, and keep SDK compile-remote schemas after locked refresh.
// Invariants: Streaming never rebinds the session to a provider session id, keepalives flow while the provider is quiet, and compaction resets client caches.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/stream_events.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
use super::*;

struct DelayedProvider {
    open_delay: Duration,
    first_event_delay: Duration,
}

#[derive(Clone, Default)]
struct SignatureSessionProvider {
    requests: Arc<std::sync::Mutex<Vec<Vec<Message>>>>,
}

#[async_trait]
impl Provider for SignatureSessionProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let first = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(messages.to_vec());
            requests.len() == 1
        };
        let mut events = vec![StreamEvent::SessionId("provider-resume-handle".into())];
        if first {
            events.extend([
                StreamEvent::ToolUseStart {
                    id: "signed-call".into(),
                    name: "provider_owned_probe".into(),
                },
                StreamEvent::ToolInputDelta("{}".into()),
                StreamEvent::ToolUseEnd,
                StreamEvent::ToolUseSignature("test-thought-signature".into()),
                StreamEvent::ToolResult {
                    tool_use_id: "signed-call".into(),
                    content: "done".into(),
                    is_error: false,
                },
            ]);
        }
        events.extend([
            StreamEvent::TextDelta("completed".into()),
            StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            },
        ]);
        Ok(Box::pin(futures::stream::iter(events.into_iter().map(Ok))))
    }

    fn name(&self) -> &str {
        "signature-session-test"
    }
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn supports_compaction(&self) -> bool {
        false
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[tokio::test]
async fn mpsc_preserves_signatures_and_never_rebinds_to_provider_session_id() {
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
    crate::config::Config::invalidate_cache();
    let provider = Arc::new(SignatureSessionProvider::default());
    let mut agent = Agent::new(provider.clone(), Registry::empty());
    let jcode_id = agent.session_id().to_string();
    for prompt in ["first turn", "second turn"] {
        agent.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: prompt.into(),
                cache_control: None,
            }],
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        agent.run_turn_streaming_mpsc(tx).await.unwrap();
        while let Ok(event) = rx.try_recv() {
            if let ServerEvent::SessionId { session_id } = event {
                assert_eq!(
                    session_id, jcode_id,
                    "provider handle must not replace jcode identity"
                );
            }
        }
    }
    assert_eq!(agent.session_id(), jcode_id);
    let saved = Session::load(&jcode_id).unwrap();
    assert_eq!(
        saved.provider_session_id.as_deref(),
        Some("provider-resume-handle")
    );
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].iter().flat_map(|message| &message.content).any(|block| matches!(
        block, ContentBlock::ToolUse { thought_signature: Some(signature), .. } if signature == "test-thought-signature"
    )), "second request must replay the persisted signature");
    assert!(requests[1].iter().flat_map(|message| &message.content).any(|block| matches!(
        block, ContentBlock::ToolResult { tool_use_id, content, .. } if tool_use_id == "signed-call" && content.ends_with("done") && !content.contains("missing")
    )), "provider-run tool result must be kept, not replaced by a missing-output placeholder");
    let saved_json = serde_json::to_value(&saved).unwrap();
    assert!(saved_json.to_string().contains("test-thought-signature"));
}

#[async_trait]
impl Provider for DelayedProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        tokio::time::sleep(self.open_delay).await;

        let first_event_delay = self.first_event_delay;
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(8);
        tokio::spawn(async move {
            tokio::time::sleep(first_event_delay).await;
            let _ = tx
                .send(Ok(StreamEvent::TextDelta("hello".to_string())))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".to_string()),
                }))
                .await;
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "delayed"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            open_delay: self.open_delay,
            first_event_delay: self.first_event_delay,
        })
    }
}

#[tokio::test]
async fn run_turn_streaming_mpsc_emits_keepalive_while_provider_is_quiet() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(DelayedProvider {
        open_delay: Duration::from_secs(2),
        first_event_delay: Duration::from_secs(2),
    });
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    agent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "test".to_string(),
            cache_control: None,
        }],
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move { agent.run_turn_streaming_mpsc(tx).await });

    let mut saw_keepalive = false;
    let keepalive_deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < keepalive_deadline {
        match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            Ok(Some(ServerEvent::Pong { id, .. })) => {
                assert_eq!(id, STREAM_KEEPALIVE_PONG_ID);
                saw_keepalive = true;
                break;
            }
            Ok(Some(ServerEvent::TextDelta { text })) => {
                panic!("expected keepalive before text delta, got: {text}");
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed before keepalive"),
            Err(_) => {
                assert!(
                    !task.is_finished(),
                    "streaming task finished before keepalive arrived"
                );
            }
        }
    }
    assert!(saw_keepalive, "expected keepalive before provider response");

    let mut saw_text = false;
    let text_deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < text_deadline {
        match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            Ok(Some(ServerEvent::TextDelta { text })) => {
                assert_eq!(text, "hello");
                saw_text = true;
                break;
            }
            Ok(Some(ServerEvent::Pong { id, .. })) => {
                assert_eq!(id, STREAM_KEEPALIVE_PONG_ID);
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed before text delta"),
            Err(_) => {
                assert!(
                    !task.is_finished(),
                    "streaming task finished before text delta arrived"
                );
            }
        }
    }

    assert!(saw_text, "expected delayed provider text after keepalive");
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn run_turn_streaming_mpsc_emits_native_compaction_for_client_cache_reset() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeCompactionStreamProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    agent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "compact this".to_string(),
            cache_control: None,
        }],
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    agent.run_turn_streaming_mpsc(tx).await.unwrap();

    let mut saw_native_compaction = false;
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::Compaction {
            trigger,
            pre_tokens,
            post_tokens,
            tokens_saved,
            messages_compacted,
            ..
        } = event
        {
            assert_eq!(trigger, "openai_native");
            assert_eq!(
                pre_tokens,
                Some(80_000),
                "remote compaction must forward the provider's pre-compaction count"
            );
            let post = post_tokens.expect("native compaction must report an estimated post count");
            assert!(
                post < 80_000,
                "post count should reflect the compacted context"
            );
            assert_eq!(tokens_saved, Some(80_000 - post));
            assert!(
                messages_compacted.is_some_and(|count| count > 0),
                "native compaction should report a non-empty compacted prefix"
            );
            saw_native_compaction = true;
        }
    }
    assert!(
        saw_native_compaction,
        "native provider compaction must reach clients so they clear KV baselines"
    );
}

#[tokio::test]
async fn sdk_custom_compile_remote_schema_survives_locked_refresh() {
    let _lock = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(SignatureSessionProvider::default());
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    crate::tool::sdk::configure(
        agent.session_id(),
        "cache-owner",
        crate::protocol::SessionToolConfig {
            enabled: Some(vec![]),
            disabled: vec![],
            system_prompt_append: None,
            custom: vec![crate::protocol::SessionToolDefinition {
                name: "compile_remote".into(),
                description: "SDK override".into(),
                parameters: serde_json::json!({"type":"object", "additionalProperties":false}),
            }],
        },
        tx,
    )
    .unwrap();
    for _ in 0..2 {
        let definitions = agent.tool_definitions().await;
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].description, "SDK override");
        assert_eq!(
            definitions[0].input_schema,
            serde_json::json!({"type":"object", "additionalProperties":false})
        );
    }
    crate::tool::sdk::remove_session(agent.session_id());
}
