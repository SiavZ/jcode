// Purpose: Check compatible provider availability, authentication headers and cached model selection.
// Invariants: Isolate runtime settings and prevent an unrelated named profile from enabling another provider.
// Outbound module/file tree:
// crates/jcode-base/src/provider_catalog_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/provider_catalog_tests/credentials.rs
// ├── crates/jcode-base/src/provider_catalog_tests/login.rs
// ├── crates/jcode-base/src/provider_catalog_tests/models.rs
// ├── crates/jcode-base/src/provider_catalog_tests_additional_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: reqwest [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

struct EnvGuard {
    vars: Vec<(String, Option<String>)>,
}

impl EnvGuard {
    fn save(keys: &[&str]) -> Self {
        let vars = keys
            .iter()
            .map(|key| (key.to_string(), jcode_env::var(key).ok()))
            .collect();
        Self { vars }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.vars {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

fn with_isolated_named_profile_availability(f: impl FnOnce()) {
    let _lock = crate::storage::lock_test_env();
    let keys = [
        "JCODE_HOME",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENAI_COMPAT_API_BASE",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
        "JCODE_OPENAI_COMPAT_LOCAL_ENABLED",
        "JCODE_TEST_NAMED_PROFILE_API_KEY",
        "OPENAI_COMPAT_API_KEY",
        "COMTEGRA_API_KEY",
        "FPT_API_KEY",
        "OLLAMA_API_KEY",
    ];
    let _guard = EnvGuard::save(&keys);
    let home = tempfile::tempdir().expect("isolated provider credentials");
    for key in keys {
        crate::env::remove_var(key);
    }
    crate::env::set_var("JCODE_HOME", home.path());
    crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", "test-named-profile");
    crate::env::set_var(
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_TEST_NAMED_PROFILE_API_KEY",
    );
    crate::env::set_var("JCODE_OPENROUTER_ENV_FILE", "test-named-profile.env");
    f();
}

#[test]
fn unconfigured_named_generic_does_not_shadow_comtegra_credentials() {
    with_isolated_named_profile_availability(|| {
        assert!(!openai_compatible_profile_is_configured(
            OPENAI_COMPAT_PROFILE
        ));
        crate::env::set_var("COMTEGRA_API_KEY", "test-comtegra-key");
        assert!(openai_compatible_profile_is_configured(COMTEGRA_PROFILE));
    });
}

#[test]
fn unconfigured_named_generic_does_not_shadow_fpt_credentials() {
    with_isolated_named_profile_availability(|| {
        assert!(!openai_compatible_profile_is_configured(
            OPENAI_COMPAT_PROFILE
        ));
        crate::env::set_var("FPT_API_KEY", "test-fpt-key");
        assert!(openai_compatible_profile_is_configured(FPT_PROFILE));
    });
}

#[test]
fn unconfigured_named_generic_does_not_shadow_enabled_local_ollama() {
    with_isolated_named_profile_availability(|| {
        crate::env::set_var(OPENAI_COMPAT_LOCAL_ENABLED_ENV, "1");
        // The active named generic endpoint still requires its own credential.
        assert!(!openai_compatible_profile_is_configured(
            OPENAI_COMPAT_PROFILE
        ));
        assert!(openai_compatible_profile_is_configured(OLLAMA_PROFILE));
    });
}

#[test]
fn configured_named_generic_does_not_enable_unconfigured_builtin_profiles() {
    with_isolated_named_profile_availability(|| {
        crate::env::set_var("JCODE_TEST_NAMED_PROFILE_API_KEY", "test-named-profile-key");
        assert!(openai_compatible_profile_is_configured(
            OPENAI_COMPAT_PROFILE
        ));
        assert!(!openai_compatible_profile_is_configured(COMTEGRA_PROFILE));
        assert!(!openai_compatible_profile_is_configured(FPT_PROFILE));
        assert!(!openai_compatible_profile_is_configured(OLLAMA_PROFILE));
    });
}

#[test]
fn anthropic_catalog_auth_uses_api_key_and_version_headers() {
    let request = apply_openai_compatible_catalog_auth(
        reqwest::Client::new().get("https://api.anthropic.com/v1/models"),
        "https://api.anthropic.com/v1",
        "test-key",
    )
    .build()
    .expect("request should build");

    assert_eq!(request.headers().get("x-api-key").unwrap(), "test-key");
    assert_eq!(
        request.headers().get("anthropic-version").unwrap(),
        ANTHROPIC_VERSION_HEADER_VALUE
    );
    assert!(request.headers().get("authorization").is_none());
}

#[test]
fn anthropic_catalog_auth_detects_host_case_insensitively() {
    let request = apply_openai_compatible_catalog_auth(
        reqwest::Client::new().get("https://api.anthropic.com/v1/models"),
        "https://API.ANTHROPIC.COM/v1",
        "test-key",
    )
    .build()
    .expect("request should build");

    assert_eq!(request.headers().get("x-api-key").unwrap(), "test-key");
    assert_eq!(
        request.headers().get("anthropic-version").unwrap(),
        ANTHROPIC_VERSION_HEADER_VALUE
    );
}

#[test]
fn generic_catalog_auth_uses_bearer_header() {
    let request = apply_openai_compatible_catalog_auth(
        reqwest::Client::new().get("https://example.com/v1/models"),
        "https://example.com/v1",
        "test-key",
    )
    .build()
    .expect("request should build");

    assert_eq!(
        request.headers().get("authorization").unwrap(),
        "Bearer test-key"
    );
    assert!(request.headers().get("x-api-key").is_none());
    assert!(request.headers().get("anthropic-version").is_none());
}

#[test]
fn matrix_profiles_have_unique_ids_and_safe_metadata() {
    let mut ids = HashSet::new();
    for profile in openai_compatible_profiles() {
        assert!(
            ids.insert(profile.id),
            "duplicate provider profile id: {}",
            profile.id
        );
        assert!(is_safe_env_key_name(profile.api_key_env));
        assert!(is_safe_env_file_name(profile.env_file));
        assert_eq!(
            normalize_api_base(profile.api_base).as_deref(),
            Some(profile.api_base)
        );
    }
}

#[test]
fn matrix_login_provider_aliases_resolve_to_canonical_ids() {
    assert_eq!(
        resolve_login_provider("subscription").map(|provider| provider.id),
        Some("jcode")
    );
    assert_eq!(
        resolve_login_provider("anthropic").map(|provider| provider.id),
        Some("claude")
    );
    assert_eq!(
        resolve_login_provider("opencodego").map(|provider| provider.id),
        Some("opencode-go")
    );
    assert_eq!(
        resolve_login_provider("z.ai").map(|provider| provider.id),
        Some("zai")
    );
    assert_eq!(
        resolve_login_provider("compat").map(|provider| provider.id),
        Some("openai-compatible")
    );
    assert_eq!(
        resolve_login_provider("aoai").map(|provider| provider.id),
        Some("azure")
    );
    assert_eq!(
        resolve_login_provider("cerberascode").map(|provider| provider.id),
        Some("cerebras")
    );
    assert_eq!(
        resolve_login_provider("bailian").map(|provider| provider.id),
        Some("alibaba-coding-plan")
    );
    assert_eq!(
        resolve_login_provider("gmail").map(|provider| provider.id),
        Some("google")
    );
}

#[test]
fn auth_issue_profile_metadata_matches_direct_provider_endpoints() {
    assert_eq!(ZAI_PROFILE.api_base, "https://api.z.ai/api/coding/paas/v4");
    assert_eq!(ZAI_PROFILE.default_model, Some("glm-4.5"));
    assert_eq!(DEEPSEEK_PROFILE.api_base, "https://api.deepseek.com");
    assert_eq!(DEEPSEEK_PROFILE.default_model, Some("deepseek-v4-flash"));
    assert_eq!(DEEPSEEK_PROFILE.setup_url, "https://api-docs.deepseek.com/");
    assert_eq!(MINIMAX_PROFILE.api_base, "https://api.minimax.io/v1");
    assert_eq!(MINIMAX_PROFILE.api_key_env, "MINIMAX_API_KEY");
    assert_eq!(
        ALIBABA_CODING_PLAN_PROFILE.api_base,
        "https://coding-intl.dashscope.aliyuncs.com/v1"
    );
    assert_eq!(COMTEGRA_PROFILE.api_base, "https://llm.comtegra.cloud/v1");
    assert_eq!(COMTEGRA_PROFILE.default_model, Some("glm-51-nvfp4"));
    assert_eq!(COMTEGRA_PROFILE.api_key_env, "COMTEGRA_API_KEY");
    assert_eq!(CEREBRAS_PROFILE.api_base, "https://api.cerebras.ai/v1");
    assert_eq!(CEREBRAS_PROFILE.default_model, Some("gpt-oss-120b"));
    assert!(!OPENAI_COMPAT_PROFILE.setup_url.contains("opencode.ai"));
}

#[test]
fn resolved_named_profile_suggests_newest_cached_live_release() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvGuard::save(&["JCODE_HOME"]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    jcode_provider_openrouter::save_disk_cache_with_source_for_namespace(
        "cerebras",
        &[
            jcode_provider_openrouter::ModelInfo {
                id: "older-model".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_700_000_000),
                ..Default::default()
            },
            jcode_provider_openrouter::ModelInfo {
                id: "newer-model".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_800_000_000),
                ..Default::default()
            },
        ],
        Some(CEREBRAS_PROFILE.api_base),
    );

    let resolved = resolve_openai_compatible_profile(CEREBRAS_PROFILE);

    assert_eq!(resolved.default_model.as_deref(), Some("newer-model"));
}

#[test]
fn resolved_named_profile_skips_non_chat_models_when_picking_newest_default() {
    // Regression: a profile's auto-selected default must never be a non-chat
    // model (TTS/speech/embeddings/image/etc.). Catalogs such as Groq expose
    // their entire model list, and the newest-released entry is frequently a
    // non-chat model (e.g. `canopylabs/orpheus-*` TTS) which previously won the
    // newest-by-created tiebreak and became the chat default.
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvGuard::save(&["JCODE_HOME"]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    jcode_provider_openrouter::save_disk_cache_with_source_for_namespace(
        "cerebras",
        &[
            jcode_provider_openrouter::ModelInfo {
                id: "older-chat-model".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_700_000_000),
                ..Default::default()
            },
            jcode_provider_openrouter::ModelInfo {
                id: "newer-chat-model".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_800_000_000),
                ..Default::default()
            },
            // Newest of all, but a non-chat (TTS) model that must be skipped.
            jcode_provider_openrouter::ModelInfo {
                id: "canopylabs/orpheus-v1-english".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_900_000_000),
                ..Default::default()
            },
            jcode_provider_openrouter::ModelInfo {
                id: "whisper-large-v3".to_string(),
                name: String::new(),
                context_length: None,
                pricing: Default::default(),
                created: Some(1_950_000_000),
                ..Default::default()
            },
        ],
        Some(CEREBRAS_PROFILE.api_base),
    );

    let resolved = resolve_openai_compatible_profile(CEREBRAS_PROFILE);

    assert_eq!(
        resolved.default_model.as_deref(),
        Some("newer-chat-model"),
        "newest *chat* model must win; non-chat models (orpheus TTS, whisper STT) are skipped"
    );
}

#[test]
fn minimax_token_plan_keys_resolve_to_china_endpoint_without_changing_international_default() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvGuard::save(&["JCODE_HOME", "MINIMAX_API_KEY", "OPENAI_API_KEY"]);
    let home = tempfile::tempdir().expect("temporary JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    crate::env::remove_var("MINIMAX_API_KEY");
    crate::env::remove_var("OPENAI_API_KEY");

    let international = resolve_openai_compatible_profile(MINIMAX_PROFILE);
    assert_eq!(international.api_base, "https://api.minimax.io/v1");
    assert_eq!(
        international.setup_url,
        "https://platform.minimax.io/docs/guides/text-generation"
    );

    let china = resolve_openai_compatible_profile_with_api_key_hint(
        MINIMAX_PROFILE,
        Some("sk-cp-test-token"),
    );
    assert_eq!(china.api_base, MINIMAX_CHINA_API_BASE);
    assert_eq!(china.setup_url, MINIMAX_CHINA_SETUP_URL);

    crate::env::set_var("OPENAI_API_KEY", "sk-cp-legacy-token");
    let legacy = resolve_openai_compatible_profile(MINIMAX_PROFILE);
    assert_eq!(legacy.api_key_env, "OPENAI_API_KEY");
    assert_eq!(legacy.api_base, MINIMAX_CHINA_API_BASE);
}

#[test]
fn auth_issue_lan_openai_compatible_bases_are_valid_for_local_model_servers() {
    assert_eq!(
        normalize_api_base("http://100.103.78.84:11434/v1").as_deref(),
        Some("http://100.103.78.84:11434/v1")
    );
    assert_eq!(
        normalize_api_base("http://hsv.local:11434/v1").as_deref(),
        Some("http://hsv.local:11434/v1")
    );
    assert_eq!(normalize_api_base("http://example.com/v1"), None);
    // Any IP literal is valid over plaintext http, private or public.
    assert_eq!(
        normalize_api_base("http://203.0.113.10:8000/v1").as_deref(),
        Some("http://203.0.113.10:8000/v1")
    );
    assert_eq!(
        normalize_api_base("http://[2001:db8::1]:8000/v1").as_deref(),
        Some("http://[2001:db8::1]:8000/v1")
    );
    // A bare IP is a direct endpoint on one machine, so it needs no key by
    // default, like loopback.
    assert!(api_base_uses_localhost("http://127.0.0.1:11434/v1"));
    assert!(api_base_uses_localhost("http://10.15.15.53:8080/v1"));
    assert!(api_base_uses_localhost("http://203.0.113.10:8080/v1"));
    assert!(!api_base_uses_localhost("https://api.openai.com/v1"));
}

#[test]
fn auth_issue_runtime_display_name_tracks_direct_compatible_profiles() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvGuard::save(&[
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
    ]);

    // This fixture switches built-in profiles, not an inherited named profile.
    crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE");
    crate::env::remove_var("JCODE_PROVIDER_PROFILE_ACTIVE");
    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "azure-openai");
    assert_eq!(runtime_provider_display_name("openrouter"), "Azure OpenAI");
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");

    apply_openai_compatible_profile_env(Some(DEEPSEEK_PROFILE));
    assert_eq!(runtime_provider_display_name("openrouter"), "DeepSeek");

    apply_openai_compatible_profile_env(Some(ZAI_PROFILE));
    assert_eq!(runtime_provider_display_name("openrouter"), "Z.AI");
}

#[path = "provider_catalog_tests/credentials.rs"]
mod credentials;
#[path = "provider_catalog_tests/login.rs"]
mod login;
#[path = "provider_catalog_tests/models.rs"]
mod models;

#[path = "provider_catalog_tests_additional_tests.rs"]
mod additional_conifer_static_fallback_preserves_catalog_except_unverified_together_alias;
