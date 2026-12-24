// Purpose: Verify mpsc streaming turns emit model-changed events when the provider switches model, profile or account mid-stream, even if the stream fails.
// Invariants: A mid-stream route change is reported once, profile-only and account-only changes are reported, and route state syncs before an error ends the turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/stream_routes.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
use super::*;

/// Provider that transparently switches its model mid-stream, mimicking the
/// Anthropic retired-model fallback (`claude-fable-5` -> `claude-opus-4-8`).
struct MidStreamModelSwitchProvider {
    model: std::sync::Mutex<String>,
    switch_to: String,
}

#[async_trait]
impl Provider for MidStreamModelSwitchProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        // Emulate the provider switching its own model state during the request.
        *self.model.lock().unwrap() = self.switch_to.clone();
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(8);
        tokio::spawn(async move {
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
        "claude"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            model: std::sync::Mutex::new(self.model.lock().unwrap().clone()),
            switch_to: self.switch_to.clone(),
        })
    }
}

#[tokio::test]
async fn run_turn_streaming_mpsc_emits_model_changed_on_midstream_switch() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(MidStreamModelSwitchProvider {
        model: std::sync::Mutex::new("claude-fable-5".to_string()),
        switch_to: "claude-opus-4-8".to_string(),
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

    let mut switched_model = None;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            Ok(Some(ServerEvent::ModelChanged { model, error, .. })) => {
                assert!(error.is_none(), "unexpected model-change error: {error:?}");
                switched_model = Some(model);
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => {
                if task.is_finished() {
                    break;
                }
            }
        }
    }

    task.await.unwrap().unwrap();
    assert_eq!(
        switched_model.as_deref(),
        Some("claude-opus-4-8"),
        "expected a ModelChanged event resyncing to the served model"
    );
}

/// Provider that keeps the model id but moves to another OpenAI-compatible
/// profile during the request (out-of-credit failover between profiles that
/// serve the same model).
struct MidStreamProfileSwitchProvider {
    profile: std::sync::Mutex<String>,
}

#[async_trait]
impl Provider for MidStreamProfileSwitchProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        *self.profile.lock().unwrap() = "prof-b".to_string();
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(8);
        tokio::spawn(async move {
            let _ = tx
                .send(Ok(StreamEvent::TextDelta("hello".to_string())))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("stop".to_string()),
                }))
                .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn display_name(&self) -> String {
        self.profile.lock().unwrap().clone()
    }

    fn model(&self) -> String {
        "glm-5.3".to_string()
    }

    fn explicit_provider_pin_for_current_model(&self) -> Option<String> {
        Some("Upstream".to_string())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            profile: std::sync::Mutex::new(self.profile.lock().unwrap().clone()),
        })
    }
}

#[tokio::test]
async fn run_turn_streaming_mpsc_emits_model_changed_when_only_the_profile_switches() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(MidStreamProfileSwitchProvider {
        profile: std::sync::Mutex::new("prof-a".to_string()),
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
    agent.run_turn_streaming_mpsc(tx).await.unwrap();

    let mut changed = None;
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::ModelChanged {
            model,
            provider_name,
            ..
        } = event
        {
            changed = Some((model, provider_name));
        }
    }
    assert_eq!(
        changed,
        Some(("glm-5.3@Upstream".to_string(), Some("prof-b".to_string()))),
        "clients must learn the turn moved to another profile, and that the pin stands"
    );
}

/// Provider that moves to another profile during the request and then fails
/// the stream before finishing the response.
struct MidStreamProfileSwitchThenErrorProvider {
    profile: std::sync::Mutex<String>,
}

#[async_trait]
impl Provider for MidStreamProfileSwitchThenErrorProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        *self.profile.lock().unwrap() = "prof-b".to_string();
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(8);
        tokio::spawn(async move {
            let _ = tx.send(Ok(StreamEvent::TextDelta("hel".to_string()))).await;
            let _ = tx
                .send(Err(anyhow::anyhow!("connection dropped mid response")))
                .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn display_name(&self) -> String {
        self.profile.lock().unwrap().clone()
    }

    fn model(&self) -> String {
        "glm-5.3".to_string()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            profile: std::sync::Mutex::new(self.profile.lock().unwrap().clone()),
        })
    }
}

#[tokio::test]
async fn run_turn_streaming_mpsc_syncs_route_change_when_the_stream_then_fails() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(MidStreamProfileSwitchThenErrorProvider {
        profile: std::sync::Mutex::new("prof-a".to_string()),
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
    let result = agent.run_turn_streaming_mpsc(tx).await;
    assert!(result.is_err(), "the stream error must still end the turn");

    let mut changed = None;
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::ModelChanged {
            model,
            provider_name,
            ..
        } = event
        {
            changed = Some((model, provider_name));
        }
    }
    assert_eq!(
        changed,
        Some(("glm-5.3".to_string(), Some("prof-b".to_string()))),
        "clients must learn the provider now routes to prof-b even though the turn failed"
    );
}

struct MidStreamAccountSwitchProvider {
    switched: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl Provider for MidStreamAccountSwitchProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.switched
            .store(true, std::sync::atomic::Ordering::Release);
        MidStreamModelSwitchProvider {
            model: std::sync::Mutex::new(self.model()),
            switch_to: self.model(),
        }
        .complete(messages, tools, system, resume_session_id)
        .await
    }

    fn name(&self) -> &str {
        "claude"
    }

    fn model(&self) -> String {
        "same-model".to_string()
    }

    fn oauth_account_label(&self) -> Option<String> {
        Some(
            if self.switched.load(std::sync::atomic::Ordering::Acquire) {
                "personal"
            } else {
                "work"
            }
            .to_string(),
        )
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            switched: std::sync::atomic::AtomicBool::new(
                self.switched.load(std::sync::atomic::Ordering::Acquire),
            ),
        })
    }
}

#[tokio::test]
async fn run_turn_streaming_mpsc_emits_account_only_change_without_email() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(MidStreamAccountSwitchProvider {
        switched: std::sync::atomic::AtomicBool::new(false),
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
    agent.run_turn_streaming_mpsc(tx).await.unwrap();
    let mut labels = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let ServerEvent::ModelChanged {
            model,
            provider_oauth_account_label,
            provider_oauth_email,
            error,
            ..
        } = event
        {
            assert_eq!(model, "same-model");
            assert!(provider_oauth_email.is_none());
            assert!(error.is_none());
            labels.push(provider_oauth_account_label);
        }
    }
    assert_eq!(labels, vec![Some("personal".to_string())]);
}
