// Purpose: Verify agent construction, clear and restore manage active pids, transient interrupt state, explicit provider pins and saved model and effort.
// Invariants: Restore and clear reset runtime interrupt and queue state, a saved account mismatch blocks the turn, and explicit pins and effort survive reload.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/session_restore.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn saved_account_restore_mismatch_blocks_model_turn() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let mut agent = Agent::new(provider, Registry::empty());
    agent.session.route_api_method = Some("openai-oauth@work".into());
    let error = agent.ensure_session_lease().unwrap_err().to_string();
    assert!(error.contains("Saved account 'work' could not be restored"));
    agent.session.route_api_method = None;
    agent.session.provider_key = Some("openai-oauth@personal".into());
    assert!(
        agent
            .ensure_session_lease()
            .unwrap_err()
            .to_string()
            .contains("personal")
    );
    agent.session.provider_key = Some("openai-oauth".into());
    assert!(agent.ensure_session_lease().is_ok());
}

#[derive(Clone)]
struct ExplicitPinProvider {
    model: Arc<std::sync::Mutex<String>>,
    pin: Arc<std::sync::Mutex<Option<String>>>,
    effort: Arc<std::sync::Mutex<Option<String>>>,
    set_model_requests: Arc<std::sync::Mutex<Vec<String>>>,
}

impl ExplicitPinProvider {
    fn new(model: &str) -> Self {
        Self {
            model: Arc::new(std::sync::Mutex::new(model.to_string())),
            pin: Arc::new(std::sync::Mutex::new(None)),
            effort: Arc::new(std::sync::Mutex::new(None)),
            set_model_requests: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl Provider for ExplicitPinProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        unreachable!("ExplicitPinProvider does not complete requests")
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn set_model(&self, request: &str) -> Result<()> {
        self.set_model_requests
            .lock()
            .unwrap()
            .push(request.to_string());
        let spec = request.strip_prefix("openrouter:").unwrap_or(request);
        let (model, pin) = spec
            .rsplit_once('@')
            .map(|(model, pin)| (model, Some(pin.to_string())))
            .unwrap_or((spec, None));
        *self.model.lock().unwrap() = model.to_string();
        *self.pin.lock().unwrap() = pin;
        Ok(())
    }

    fn explicit_provider_pin_for_current_model(&self) -> Option<String> {
        self.pin.lock().unwrap().clone()
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.effort.lock().unwrap().clone()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        *self.effort.lock().unwrap() = Some(effort.to_string());
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[tokio::test]
async fn new_agent_registers_active_pid_and_clear_swaps_it() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);

    let first_session_id = agent.session_id().to_string();
    assert!(
        crate::session::active_session_ids().contains(&first_session_id),
        "fresh agent session should be tracked as active"
    );

    agent.clear();

    let second_session_id = agent.session_id().to_string();
    let active = crate::session::active_session_ids();
    assert_ne!(first_session_id, second_session_id);
    assert!(
        active.contains(&second_session_id),
        "replacement session should be tracked as active"
    );
    assert!(
        !active.contains(&first_session_id),
        "cleared session should no longer be tracked as active"
    );
}

fn seed_transient_session_state(agent: &mut Agent) {
    agent.push_alert("pending alert".to_string());
    agent.queue_soft_interrupt(
        "queued interrupt".to_string(),
        Vec::new(),
        true,
        SoftInterruptSource::User,
    );
    agent.background_tool_signal.fire();
    agent.request_graceful_shutdown();
    agent.tool_call_ids.insert("tool_call_old".to_string());
    agent.tool_result_ids.insert("tool_result_old".to_string());
    agent.tool_output_scan_index = 7;
    agent.last_upstream_provider = Some("upstream_old".to_string());
    agent.last_connection_type = Some("websocket".to_string());
    agent.last_usage = TokenUsage {
        input_tokens: 11,
        output_tokens: 17,
        cache_read_input_tokens: Some(3),
        cache_creation_input_tokens: Some(5),
        prompt_tokens: Some(19),
        pricing: Some(crate::protocol::UsagePricingStatus::Metered { nanos: 7 }),
    };
    agent.locked_tools = Some(vec![ToolDefinition {
        name: "test_tool".to_string(),
        description: "test tool".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
        defer_loading: false,
    }]);
}

#[tokio::test]
async fn clear_resets_runtime_interrupt_and_queue_state() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);

    seed_transient_session_state(&mut agent);
    assert_eq!(agent.soft_interrupt_count(), 1);
    assert!(agent.background_tool_signal().is_set());
    assert!(agent.graceful_shutdown_signal().is_set());

    agent.clear();

    assert_eq!(agent.soft_interrupt_count(), 0);
    assert!(!agent.background_tool_signal().is_set());
    assert!(!agent.graceful_shutdown_signal().is_set());
    assert_eq!(agent.pending_alert_count(), 0);
    assert!(agent.tool_call_ids.is_empty());
    assert!(agent.tool_result_ids.is_empty());
    assert_eq!(agent.tool_output_scan_index, 0);
    assert!(agent.last_upstream_provider.is_none());
    assert!(agent.last_connection_type.is_none());
    assert_eq!(agent.last_usage.input_tokens, 0);
    assert_eq!(agent.last_usage.output_tokens, 0);
    assert!(agent.locked_tools.is_none());
}

#[tokio::test]
async fn restore_session_resets_runtime_interrupt_and_queue_state() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);

    let mut restored_session = crate::session::Session::create_with_id(
        "session_restore_resets_runtime_state".to_string(),
        None,
        None,
    );
    restored_session
        .save_prepared()
        .expect("save restored session");

    seed_transient_session_state(&mut agent);
    assert_eq!(agent.soft_interrupt_count(), 1);
    assert!(agent.background_tool_signal().is_set());
    assert!(agent.graceful_shutdown_signal().is_set());

    let status = agent
        .restore_session(&restored_session.id)
        .expect("restore session should succeed");

    assert_eq!(status, crate::session::SessionStatus::Active);
    assert_eq!(agent.session_id(), restored_session.id);
    assert_eq!(agent.soft_interrupt_count(), 0);
    assert!(!agent.background_tool_signal().is_set());
    assert!(!agent.graceful_shutdown_signal().is_set());
    assert_eq!(agent.pending_alert_count(), 0);
    assert!(agent.tool_call_ids.is_empty());
    assert!(agent.tool_result_ids.is_empty());
    assert_eq!(agent.tool_output_scan_index, 0);
    assert!(agent.last_upstream_provider.is_none());
    assert!(agent.last_connection_type.is_none());
    assert_eq!(agent.last_usage.input_tokens, 0);
    assert_eq!(agent.last_usage.output_tokens, 0);
    assert!(agent.locked_tools.is_none());
}

#[tokio::test]
async fn explicit_provider_pin_is_persisted_and_reapplied_on_restore() {
    let _guard = crate::storage::lock_test_env();
    let provider = Arc::new(ExplicitPinProvider::new("z-ai/glm-5.2"));
    let provider_dyn: Arc<dyn Provider> = provider.clone();
    let registry = Registry::new(provider_dyn.clone()).await;
    let mut agent = Agent::new(provider_dyn, registry);
    // Untouched sessions are not persisted (783c979a0); materialize the
    // snapshot so the pin written by set_model lands on disk.
    agent
        .session
        .save_prepared()
        .expect("materialize session snapshot");

    agent
        .set_model("z-ai/glm-5.2@Novita")
        .expect("set explicitly pinned model");
    assert_eq!(agent.provider_model(), "z-ai/glm-5.2@Novita");
    let persisted = crate::session::Session::load(agent.session_id()).expect("load saved session");
    assert_eq!(persisted.model.as_deref(), Some("z-ai/glm-5.2@Novita"));

    let restored_provider = Arc::new(ExplicitPinProvider::new("other/model"));
    let restored_provider_dyn: Arc<dyn Provider> = restored_provider.clone();
    let restored_registry = Registry::new(restored_provider_dyn.clone()).await;
    let restored_agent =
        Agent::new_with_session(restored_provider_dyn, restored_registry, persisted, None);

    assert_eq!(
        restored_provider
            .set_model_requests
            .lock()
            .unwrap()
            .as_slice(),
        ["openrouter:z-ai/glm-5.2@Novita"]
    );
    assert_eq!(restored_agent.provider_model(), "z-ai/glm-5.2@Novita");
}

#[tokio::test]
async fn explicit_model_and_effort_on_empty_session_survive_reload_resume() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    let provider: Arc<dyn Provider> = Arc::new(ExplicitPinProvider::new("default/model"));
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    assert_eq!(agent.session.visible_conversation_message_count(), 0);

    // `/model` before the first message, then `/server-reload`: the new
    // server process can only resume what is on disk.
    agent.set_model("z-ai/glm-5.2").expect("set model");
    agent.set_reasoning_effort("high").expect("set effort");

    let resumed_provider = Arc::new(ExplicitPinProvider::new("default/model"));
    let resumed_provider_dyn: Arc<dyn Provider> = resumed_provider.clone();
    let resumed_registry = Registry::new(resumed_provider_dyn.clone()).await;
    let mut resumed = Agent::new(resumed_provider_dyn, resumed_registry);
    resumed
        .restore_session(agent.session_id())
        .expect("empty session with an explicit model choice is on disk");

    assert_eq!(resumed.provider_model(), "z-ai/glm-5.2");
    assert_eq!(resumed_provider.reasoning_effort().as_deref(), Some("high"));
}
