// Purpose: Check profile uniqueness, provider-specific configuration, removed registrations and URL handling.
// Invariants: Prevent personal providers from returning as built-ins and preserve intentional native and subscription identities.
// Outbound module/file tree:
// crates/jcode-provider-metadata/src/tests.rs
// ├── crates/jcode-provider-metadata/src/lib.rs
// └── crates/jcode-provider-metadata/src/tests/selection.rs
use super::*;
use std::collections::HashSet;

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
fn zai_login_identifies_coding_plan_subscription_key() {
    let provider = resolve_login_provider("zai").expect("Z.AI provider");
    assert_eq!(provider.auth_kind, LoginProviderAuthKind::ApiKey);
    assert_eq!(provider.menu_detail, "Coding Plan subscription API key");

    let LoginProviderTarget::OpenAiCompatible(profile) = provider.target else {
        panic!("Z.AI must use its OpenAI-compatible Coding Plan endpoint");
    };
    assert_eq!(profile.api_base, "https://api.z.ai/api/coding/paas/v4");
    assert_eq!(profile.setup_url, "https://docs.z.ai/devpack/quick-start");
}

#[test]
fn orcarouter_login_identifies_openai_compatible_endpoint() {
    let provider = resolve_login_selection("orcarouter", &cli_login_providers())
        .expect("OrcaRouter CLI login provider");
    let LoginProviderTarget::OpenAiCompatible(profile) = provider.target else {
        panic!("OrcaRouter should use the OpenAI-compatible runtime");
    };

    assert_eq!(profile.id, "orcarouter");
    assert_eq!(profile.api_base, "https://api.orcarouter.ai/v1");
    assert_eq!(profile.api_key_env, "ORCAROUTER_API_KEY");
    assert!(profile.requires_api_key);
}

#[test]
fn removed_personal_providers_are_not_builtin_registrations() {
    for id in [
        "czc",
        "czc-glm",
        "czc-kimi",
        "kimikx",
        "opencode-kimikx",
        "neokens",
        "opencode-neokens",
        "opencode-neokens-claude",
        "nyxos",
        "opencode-nyxos",
        "quatarly",
        "opencode-quatarly",
        "openference",
        "opencode-openference",
        "secretgpt",
        "opencode-secretgpt",
        "ntl",
        "ntl-direct",
        "opencode-ntl",
        "vsllm",
        "vsllm-api",
        "vs-llm",
        "weiyun",
        "yuanyuan-ai",
        "llmapi",
        "opencode-llmapi",
    ] {
        assert!(resolve_login_provider(id).is_none(), "{id}");
        assert!(
            resolve_login_selection(id, &cli_login_providers()).is_none(),
            "{id}"
        );
        assert!(
            openai_compatible_profiles()
                .iter()
                .all(|profile| profile.id != id),
            "{id}"
        );
    }
}

#[test]
fn normalize_api_base_accepts_private_http_hosts() {
    assert_eq!(
        normalize_api_base("http://192.168.1.25:8000/v1/").as_deref(),
        Some("http://192.168.1.25:8000/v1")
    );
    assert_eq!(
        normalize_api_base("http://10.0.0.8:11434/v1").as_deref(),
        Some("http://10.0.0.8:11434/v1")
    );
    assert_eq!(
        normalize_api_base("http://100.103.78.84:11434/v1").as_deref(),
        Some("http://100.103.78.84:11434/v1")
    );
    assert_eq!(
        normalize_api_base("http://hsv.local:11434/v1").as_deref(),
        Some("http://hsv.local:11434/v1")
    );
    assert_eq!(
        normalize_api_base("http://[fd00::1]:8080/v1").as_deref(),
        Some("http://[fd00::1]:8080/v1")
    );
}

#[test]
fn normalize_api_base_accepts_any_ip_http_host() {
    // A bare IP names a single machine, so plaintext http is allowed even
    // when that address is public.
    assert_eq!(
        normalize_api_base("http://8.8.8.8/v1").as_deref(),
        Some("http://8.8.8.8/v1")
    );
    assert_eq!(
        normalize_api_base("http://203.0.113.10:8080/v1/").as_deref(),
        Some("http://203.0.113.10:8080/v1")
    );
    assert_eq!(
        normalize_api_base("http://[2001:db8::1]:8080/v1").as_deref(),
        Some("http://[2001:db8::1]:8080/v1")
    );
    // Named hosts still need a local name or https.
    assert_eq!(normalize_api_base("http://example.com/v1"), None);
    assert_eq!(
        normalize_api_base("https://example.com/v1").as_deref(),
        Some("https://example.com/v1")
    );
}

#[test]
fn alibaba_coding_plan_uses_current_international_endpoint() {
    assert_eq!(
        ALIBABA_CODING_PLAN_PROFILE.api_base,
        "https://coding-intl.dashscope.aliyuncs.com/v1"
    );
}

#[test]
fn resolve_login_provider_loose_matches_id_alias_and_display_name() {
    // id
    assert_eq!(
        resolve_login_provider_loose("anthropic-api").map(|d| d.id),
        Some("anthropic-api")
    );
    // alias
    assert_eq!(
        resolve_login_provider_loose("claude-api").map(|d| d.id),
        Some("anthropic-api")
    );
    // display name (the form LoginCompleted carries for API-key paste logins)
    assert_eq!(
        resolve_login_provider_loose("Anthropic API").map(|d| d.id),
        Some("anthropic-api")
    );
    // display name is matched case-insensitively
    assert_eq!(
        resolve_login_provider_loose("anthropic api").map(|d| d.id),
        Some("anthropic-api")
    );
    // unknown input stays unresolved
    assert_eq!(resolve_login_provider_loose("not-a-provider"), None);
}

#[test]
fn resolve_login_provider_loose_resolves_every_descriptor_by_id_and_display_name() {
    // Guards the LoginCompleted attribution path: the TUI publishes either a
    // descriptor id (OAuth logins) or a display label (API-key paste logins),
    // and both must resolve so the post-login auth-change refresh is
    // attributed to the right provider instead of falling back to the
    // session's active provider.
    for descriptor in login_providers() {
        assert_eq!(
            resolve_login_provider_loose(descriptor.id).map(|d| d.id),
            Some(descriptor.id),
            "descriptor id {:?} should resolve",
            descriptor.id
        );
        assert_eq!(
            resolve_login_provider_loose(descriptor.display_name).map(|d| d.id),
            Some(descriptor.id),
            "display name {:?} (id {:?}) should resolve",
            descriptor.display_name,
            descriptor.id
        );
    }
}

#[test]
fn muse_subscription_login_is_device_code_without_stealing_muse_alias() {
    let provider = resolve_login_provider("muse-subscription").expect("muse-subscription");
    assert_eq!(provider, MUSE_SUBSCRIPTION_LOGIN_PROVIDER);
    assert_eq!(provider.auth_kind, LoginProviderAuthKind::DeviceCode);
    assert_eq!(provider.display_name, "Muse subscription (experimental)");
    // The bare `muse` alias stays with pay-as-you-go meta-muse.
    assert_eq!(
        resolve_login_provider("muse").map(|provider| provider.id),
        Some("meta-muse")
    );
    assert_eq!(
        resolve_login_provider("muse-sub").map(|provider| provider.id),
        Some("muse-subscription")
    );
    let LoginProviderTarget::OpenAiCompatible(profile) = provider.target else {
        panic!("muse-subscription must share the OpenAiCompatible target");
    };
    assert_eq!(profile, MUSE_SUBSCRIPTION_PROFILE);
    // Coordinator pins this exact tuple for credential resolution.
    assert_eq!(profile.api_base, "https://api.meta.ai/v1");
    assert_eq!(profile.api_key_env, "JCODE_MUSE_SUBSCRIPTION_API_KEY");
    assert_eq!(profile.env_file, "muse-subscription.env");
    // STANDARD default; contributor is never auto-selected.
    assert_eq!(profile.default_model, Some("muse-spark-1.3"));
    assert!(openai_compatible_profiles().contains(&MUSE_SUBSCRIPTION_PROFILE));
    for providers in [
        cli_login_providers(),
        tui_login_providers(),
        server_bootstrap_login_providers(),
        auto_init_login_providers(),
        auth_status_login_providers(),
    ] {
        assert_eq!(
            resolve_login_selection("muse-subscription", &providers),
            Some(MUSE_SUBSCRIPTION_LOGIN_PROVIDER)
        );
    }
}

#[test]
fn minimax_profile_uses_official_openai_compatible_configuration() {
    assert_eq!(MINIMAX_PROFILE.api_base, "https://api.minimax.io/v1");
    assert_eq!(MINIMAX_PROFILE.api_key_env, "MINIMAX_API_KEY");
}

#[test]
fn novita_profile_and_login_are_available_on_all_surfaces() {
    assert_eq!(NOVITA_PROFILE.api_base, "https://api.novita.ai/openai");
    assert_eq!(NOVITA_PROFILE.api_key_env, "NOVITA_API_KEY");
    assert_eq!(NOVITA_PROFILE.env_file, "novita.env");
    assert_eq!(NOVITA_PROFILE.default_model, Some("zai-org/glm-5.3"));
    const { assert!(NOVITA_PROFILE.requires_api_key) };
    assert!(openai_compatible_profiles().contains(&NOVITA_PROFILE));
    for input in ["novita", "novita-ai", "novita.ai", " NOVITA "] {
        assert_eq!(resolve_login_provider(input), Some(NOVITA_LOGIN_PROVIDER));
    }
    assert_eq!(
        resolve_login_provider_loose("Novita AI"),
        Some(NOVITA_LOGIN_PROVIDER)
    );
    assert_eq!(
        NOVITA_LOGIN_PROVIDER.auth_kind,
        LoginProviderAuthKind::ApiKey
    );
    assert_eq!(
        NOVITA_LOGIN_PROVIDER.target,
        LoginProviderTarget::OpenAiCompatible(NOVITA_PROFILE)
    );
    for providers in [
        cli_login_providers(),
        tui_login_providers(),
        server_bootstrap_login_providers(),
        auto_init_login_providers(),
        auth_status_login_providers(),
    ] {
        assert_eq!(
            resolve_login_selection("novita", &providers),
            Some(NOVITA_LOGIN_PROVIDER)
        );
    }
}

#[test]
fn nvidia_nim_profile_uses_hosted_openai_compatible_configuration() {
    assert_eq!(
        NVIDIA_NIM_PROFILE.api_base,
        "https://integrate.api.nvidia.com/v1"
    );
    assert_eq!(NVIDIA_NIM_PROFILE.api_key_env, "NVIDIA_API_KEY");
    assert_eq!(NVIDIA_NIM_PROFILE.env_file, "nvidia-nim.env");
    assert_eq!(
        NVIDIA_NIM_PROFILE.default_model,
        Some("nvidia/llama-3.1-nemotron-ultra-253b-v1")
    );
    assert!(matches!(
        NVIDIA_NIM_LOGIN_PROVIDER.target,
        LoginProviderTarget::OpenAiCompatible(profile) if profile.id == "nvidia-nim"
    ));
}

#[test]
fn cerebras_profile_uses_official_openai_compatible_configuration() {
    assert_eq!(CEREBRAS_PROFILE.id, "cerebras");
    assert_eq!(CEREBRAS_PROFILE.display_name, "Cerebras");
    assert_eq!(CEREBRAS_PROFILE.api_base, "https://api.cerebras.ai/v1");
    assert_eq!(CEREBRAS_PROFILE.api_key_env, "CEREBRAS_API_KEY");
    assert_eq!(CEREBRAS_PROFILE.env_file, "cerebras.env");
    assert_eq!(
        CEREBRAS_PROFILE.setup_url,
        "https://inference-docs.cerebras.ai/introduction"
    );
    assert_eq!(CEREBRAS_PROFILE.default_model, Some("gpt-oss-120b"));
    const { assert!(CEREBRAS_PROFILE.requires_api_key) };
    assert_eq!(
        CEREBRAS_LOGIN_PROVIDER.auth_kind,
        LoginProviderAuthKind::ApiKey
    );
    assert_eq!(
        CEREBRAS_LOGIN_PROVIDER.auth_state_key,
        LoginProviderAuthStateKey::OpenRouterLike
    );
    assert!(matches!(
        CEREBRAS_LOGIN_PROVIDER.target,
        LoginProviderTarget::OpenAiCompatible(profile) if profile.id == "cerebras"
    ));
}

#[test]
fn belvedir_profile_uses_official_inference_router_configuration() {
    assert_eq!(BELVEDIR_PROFILE.id, "belvedir");
    assert_eq!(BELVEDIR_PROFILE.display_name, "Belvedir");
    assert_eq!(
        BELVEDIR_PROFILE.api_base,
        "https://platform.belvedir.ai/api/v1/route"
    );
    assert_eq!(BELVEDIR_PROFILE.api_key_env, "BELVEDIR_API_KEY");
    assert_eq!(BELVEDIR_PROFILE.env_file, "belvedir.env");
    assert_eq!(BELVEDIR_PROFILE.default_model, Some("auto"));
    const { assert!(BELVEDIR_PROFILE.requires_api_key) };

    let provider = resolve_login_provider("belvedir.ai").expect("Belvedir alias resolves");
    assert_eq!(provider.id, "belvedir");
    assert_eq!(
        provider.target,
        LoginProviderTarget::OpenAiCompatible(BELVEDIR_PROFILE)
    );
}

#[test]
fn ollama_profile_is_local_openai_compatible_without_required_api_key() {
    assert_eq!(OLLAMA_PROFILE.id, "ollama");
    assert_eq!(OLLAMA_PROFILE.api_base, "http://localhost:11434/v1");
    assert_eq!(OLLAMA_PROFILE.api_key_env, "OLLAMA_API_KEY");
    assert_eq!(OLLAMA_PROFILE.env_file, "ollama.env");
    assert_eq!(
        OLLAMA_PROFILE.setup_url,
        "https://docs.ollama.com/api/openai-compatibility"
    );
    assert_eq!(OLLAMA_PROFILE.default_model, None);
    const {
        assert!(!OLLAMA_PROFILE.requires_api_key);
    }

    assert_eq!(
        OLLAMA_LOGIN_PROVIDER.auth_kind,
        LoginProviderAuthKind::Local
    );
    assert_eq!(OLLAMA_LOGIN_PROVIDER.auth_status_method, "local endpoint");
    assert!(matches!(
        OLLAMA_LOGIN_PROVIDER.target,
        LoginProviderTarget::OpenAiCompatible(profile) if profile.id == "ollama"
    ));
}

mod selection;
