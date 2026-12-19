// Purpose: Model a failed switch and verify OpenAI and Claude initialization after credentials change.
// Invariants: Retry selection once after reconciliation and reflect saved API and OAuth state in available routes.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/auth_refresh.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/session_restore.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// └── external: std [test]
#[derive(Clone)]
struct SetModelAuthRefreshMockProvider {
    refreshed: Arc<std::sync::atomic::AtomicBool>,
    attempts: Arc<std::sync::atomic::AtomicUsize>,
    selected_model: Arc<std::sync::Mutex<Option<String>>>,
}

#[async_trait::async_trait]
impl Provider for SetModelAuthRefreshMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        unimplemented!("SetModelAuthRefreshMockProvider")
    }

    fn name(&self) -> &str {
        "set-model-auth-refresh-mock"
    }

    fn model(&self) -> String {
        self.selected_model
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "gpt-5.4".to_string())
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.refreshed.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("Claude credentials not available");
        }
        *self.selected_model.lock().unwrap() = Some(model.to_string());
        Ok(())
    }

    fn on_auth_changed(&self) {
        self.refreshed
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_set_model_with_auth_refresh_reloads_auth_and_retries_once() {
    let provider = SetModelAuthRefreshMockProvider {
        refreshed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        attempts: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        selected_model: Arc::new(std::sync::Mutex::new(None)),
    };

    set_model_with_auth_refresh(&provider, "claude-opus-4-6").expect("auth refresh retry succeeds");

    assert!(provider.refreshed.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        provider.attempts.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "restore should try once, reload auth, then retry once"
    );
    assert_eq!(provider.model(), "claude-opus-4-6");
}

#[test]
fn test_on_auth_changed_hot_initializes_openai_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::OpenAI),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::OpenAI),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        crate::auth::codex::upsert_account_from_tokens(
            "openai-1",
            "test-access-token",
            "test-refresh-token",
            None,
            None,
        )
        .expect("save test OpenAI auth");

        provider.on_auth_changed();

        assert!(provider.openai_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "OpenAI"
                && route.api_method_kind() == ModelRouteApiMethod::OpenAIOAuth
                && jcode_provider_core::oauth_account_label(&route.api_method)
                    == crate::auth::codex::active_account_label().as_deref()
                && route.available
        }));
    });
}

#[test]
fn test_on_auth_changed_refreshes_existing_openai_provider_credentials() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        crate::auth::codex::upsert_account_from_tokens(
            "openai-1",
            "stale-access-token",
            "test-refresh-token",
            None,
            None,
        )
        .expect("save stale test OpenAI auth");

        // The concrete OpenAI runtime lives downstream; token refresh itself is
        // covered by jcode-provider-openai-runtime's tests. Here we assert the
        // MultiProvider wiring: on_auth_changed must call reload_credentials()
        // on an existing OpenAI runtime instead of replacing it.
        let existing = test_openai_runtime();

        crate::auth::codex::upsert_account_from_tokens(
            "openai-1",
            "fresh-access-token",
            "test-refresh-token",
            None,
            None,
        )
        .expect("save fresh test OpenAI auth");

        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(Some(Arc::clone(&existing) as Arc<dyn Provider>)),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::OpenAI),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::OpenAI),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        provider.on_auth_changed();

        let openai = provider
            .openai_provider()
            .expect("existing openai provider");
        assert!(
            Arc::ptr_eq(&openai, &(existing as Arc<dyn Provider>)),
            "on_auth_changed must reload credentials in place, not replace the runtime"
        );
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_anthropic_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::Claude),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Claude),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: "claude-1".to_string(),
            access: "test-access-token".to_string(),
            refresh: "test-refresh-token".to_string(),
            expires: i64::MAX,
            email: None,
            scopes: Vec::new(),
            subscription_type: None,
        })
        .expect("save test Claude auth");

        provider.on_auth_changed();

        assert!(provider.anthropic_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Anthropic"
                && route.api_method_kind() == ModelRouteApiMethod::ClaudeOAuth
                && jcode_provider_core::oauth_account_label(&route.api_method)
                    == crate::auth::claude::active_account_label().as_deref()
                && route.available
        }));
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_anthropic_from_api_key_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::Claude),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Claude),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        crate::provider_catalog::save_env_value_to_env_file(
            "ANTHROPIC_API_KEY",
            "anthropic.env",
            Some("sk-ant-test-key"),
        )
        .expect("save test Anthropic API key");

        provider.on_auth_changed();

        assert!(provider.anthropic_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Anthropic" && route.api_method == "claude-api" && route.available
        }));
    });
}

#[test]
fn test_startup_initializes_anthropic_from_saved_api_key_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        crate::provider_catalog::save_env_value_to_env_file(
            "ANTHROPIC_API_KEY",
            "anthropic.env",
            Some("sk-ant-test-key"),
        )
        .expect("save test Anthropic API key");

        crate::auth::AuthStatus::invalidate_cache();
        let provider = MultiProvider::new_with_auth_status(crate::auth::AuthStatus::check());

        assert!(provider.anthropic_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Anthropic" && route.api_method == "claude-api" && route.available
        }));
    });
}

#[test]
fn test_anthropic_model_routes_keep_plain_4_6_available_without_extra_usage() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::Claude),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Claude),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: "claude-1".to_string(),
            access: "test-access-token".to_string(),
            refresh: "test-refresh-token".to_string(),
            expires: i64::MAX,
            email: None,
            scopes: Vec::new(),
            subscription_type: None,
        })
        .expect("save test Claude auth");

        provider.on_auth_changed();

        let routes = provider.model_routes();
        let plain_opus = routes
            .iter()
            .find(|route| {
                route.provider == "Anthropic"
                    && route.api_method_kind() == ModelRouteApiMethod::ClaudeOAuth
                    && jcode_provider_core::oauth_account_label(&route.api_method)
                        == crate::auth::claude::active_account_label().as_deref()
                    && route.model == "claude-opus-4-6"
            })
            .expect("plain opus route");
        assert!(plain_opus.available);
        assert_eq!(plain_opus.detail, "account Email unavailable");

        let opus_1m = routes
            .iter()
            .find(|route| {
                route.provider == "Anthropic"
                    && route.api_method_kind() == ModelRouteApiMethod::ClaudeOAuth
                    && jcode_provider_core::oauth_account_label(&route.api_method)
                        == crate::auth::claude::active_account_label().as_deref()
                    && route.model == "claude-opus-4-6[1m]"
            })
            .expect("1m opus route");
        assert!(!opus_1m.available);
        assert_eq!(
            opus_1m.detail,
            "account Email unavailable · requires extra usage"
        );
    });
}

#[path = "external_auth_refresh.rs"]
mod external_auth_refresh;
