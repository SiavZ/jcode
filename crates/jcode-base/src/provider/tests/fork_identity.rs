// Purpose: Check reconstructed switch requests, compatible reasoning and explicit provider selection.
// Invariants: A fork must retain the selected route and credential identity without making startup preference permanent.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/fork_identity.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn test_multi_provider_fork_switch_request_preserves_route_identity_state_space() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        crate::env::set_var("OPENAI_API_KEY", "sk-test-openai-api-key");
        crate::auth::codex::upsert_account_from_tokens(
            "openai-1",
            "oauth-access-token",
            "oauth-refresh-token",
            None,
            None,
        )
        .expect("save OpenAI OAuth account");
        let openai = test_openai_runtime();
        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(Some(openai)),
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
            initial_provider: None,
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        let generation_before = crate::provider::pricing::auth_pricing_generation();
        provider
            .set_model("openai-api:gpt-5.5")
            .expect("API-key route should be selectable");
        let api_route_memo_key = provider.routes_memo_key();
        assert_eq!(
            crate::provider::pricing::auth_pricing_generation(),
            generation_before,
            "restoring an in-memory credential route must not invalidate global catalogs"
        );
        assert_eq!(
            provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
            "openai-api:gpt-5.5"
        );
        let _fork = provider.fork();
        assert_eq!(
            crate::provider::pricing::auth_pricing_generation(),
            generation_before,
            "forking a provider must not invalidate global catalogs"
        );
        provider
            .set_model("openai-oauth:gpt-5.5")
            .expect("OAuth route should be selectable");
        assert_ne!(
            provider.routes_memo_key(),
            api_route_memo_key,
            "OAuth and API-key catalogs need distinct shared memo keys"
        );
        assert_eq!(
            crate::provider::pricing::auth_pricing_generation(),
            generation_before
        );
        assert_eq!(
            provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
            "openai-oauth:gpt-5.5"
        );
    });

    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test-api-key");
        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: "claude-1".to_string(),
            access: "oauth-access-token".to_string(),
            refresh: "oauth-refresh-token".to_string(),
            expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
            email: None,
            subscription_type: Some("max".to_string()),
            scopes: vec!["user:inference".to_string()],
        })
        .expect("save Claude OAuth account");
        let anthropic = test_anthropic_runtime();
        let provider = MultiProvider {
            anthropic: RwLock::new(Some(anthropic)),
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
            initial_provider: None,
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        provider
            .set_model("claude-oauth:claude-opus-4-6")
            .expect("OAuth route should be selectable");
        assert_eq!(
            provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
            "claude-oauth:claude-opus-4-6"
        );
        provider
            .set_model("claude-api:claude-opus-4-6")
            .expect("API-key route should be selectable");
        assert_eq!(
            provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
            "claude-api:claude-opus-4-6"
        );
    });

    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        crate::env::set_var("CEREBRAS_API_KEY", "test-cerebras-key");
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
            initial_provider: None,
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };
        provider
            .set_model("cerebras:qwen-3-235b-a22b-instruct-2507")
            .expect("profile-prefixed Cerebras route should be selectable");
        assert_eq!(
            provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
            "cerebras:qwen-3-235b-a22b-instruct-2507"
        );
    });

    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            let openrouter =
                test_openrouter_runtime().expect("openrouter provider should initialize");
            let provider = MultiProvider {
                anthropic: RwLock::new(None),
                openai: RwLock::new(None),
                copilot_api: RwLock::new(None),
                antigravity: RwLock::new(None),
                gemini: RwLock::new(None),
                cursor: RwLock::new(None),
                claude_code: RwLock::new(None),
                bedrock: RwLock::new(None),
                openrouter: RwLock::new(Some(openrouter)),
                openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
                active_openai_compatible_profile: RwLock::new(None),
                session_id: RwLock::new(None),
                active: RwLock::new(ActiveProvider::OpenRouter),
                startup_notices: RwLock::new(Vec::new()),
                initial_provider: None,
                catalog_scope: next_catalog_scope(),
                routes_memo: std::sync::Mutex::new(None),
                post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                account_failover: Default::default(),
            };

            provider
                .set_model("openrouter:openai/gpt-5.4@OpenAI")
                .expect("OpenRouter provider-pinned route should be selectable");
            assert_eq!(
                provider.fork_model_switch_request(provider.active_provider(), &provider.model()),
                "openrouter:openai/gpt-5.4@OpenAI"
            );
        })
    });
}

#[test]
fn test_deepseek_direct_profile_supports_reasoning_effort_via_multi_provider() {
    with_clean_provider_test_env(|| {
        with_env_var("DEEPSEEK_API_KEY", "test-deepseek-key", || {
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
                initial_provider: None,
                catalog_scope: next_catalog_scope(),
                routes_memo: std::sync::Mutex::new(None),
                post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                account_failover: Default::default(),
            };

            provider
                .set_model("deepseek:deepseek-v4-pro")
                .expect("DeepSeek profile-prefixed model should initialize direct provider");

            assert_eq!(
                provider.available_efforts(),
                vec!["none", "low", "medium", "high", "max", "swarm"]
            );
            provider
                .set_reasoning_effort("max")
                .expect("/effort max should work for direct DeepSeek profile");
            assert_eq!(provider.reasoning_effort().as_deref(), Some("max"));
        })
    });
}

#[test]
fn test_explicit_copilot_prefix_treats_claude_like_model_as_provider_local() {
    with_clean_provider_test_env(|| {
        let copilot = test_copilot_runtime();
        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(Some(copilot)),
            antigravity: RwLock::new(None),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::Copilot),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Copilot),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        provider
            .set_model("copilot:claude-sonnet-4.6")
            .expect("explicit Copilot route should accept Copilot's dotted Claude model ID");

        assert_eq!(provider.active_provider(), ActiveProvider::Copilot);
        assert_eq!(provider.model(), "claude-sonnet-4.6");
    });
}

#[test]
fn test_initial_provider_does_not_block_provider_specific_model_switch() {
    with_clean_provider_test_env(|| {
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            let openrouter =
                test_openrouter_runtime().expect("openrouter provider should initialize");
            let provider = MultiProvider {
                anthropic: RwLock::new(None),
                openai: RwLock::new(None),
                copilot_api: RwLock::new(None),
                antigravity: RwLock::new(None),
                gemini: RwLock::new(None),
                cursor: RwLock::new(Some(test_cursor_runtime())),
                claude_code: RwLock::new(None),
                bedrock: RwLock::new(None),
                openrouter: RwLock::new(Some(openrouter)),
                openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
                active_openai_compatible_profile: RwLock::new(None),
                session_id: RwLock::new(None),
                active: RwLock::new(ActiveProvider::OpenRouter),
                startup_notices: RwLock::new(Vec::new()),
                initial_provider: Some(ActiveProvider::OpenRouter),
                catalog_scope: next_catalog_scope(),
                routes_memo: std::sync::Mutex::new(None),
                post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                account_failover: Default::default(),
            };

            provider
                .set_model("cursor:gpt-5")
                .expect("an initial OpenRouter selection must allow switching to Cursor");

            assert_eq!(provider.active_provider(), ActiveProvider::Cursor);
            assert_eq!(provider.model(), "gpt-5");
        })
    });
}
