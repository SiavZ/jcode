// Purpose: Check model names, credential labels and placeholders while connecting.
// Invariants: Restore each environment variable that a test changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/header_tests/model_and_auth.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/model_names.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// └── crates/jcode-tui/src/tui/ui_header/secondary.rs
use super::*;

#[test]
fn prettify_model_id_title_cases_unknown_models() {
    assert_eq!(prettify_model_id("claude-fable-5"), "Claude Fable 5");
    assert_eq!(prettify_model_id("grok-code-fast-1"), "Grok Code Fast 1");
    assert_eq!(prettify_model_id("kimi_k2"), "Kimi K2");
    assert_eq!(
        prettify_model_id("gemini-3-pro-preview"),
        "Gemini 3 Pro Preview"
    );
    assert_eq!(prettify_model_id("deepseek-chat"), "Deepseek Chat");
    assert_eq!(
        prettify_model_id("mistral-large-2411"),
        "Mistral Large 2411"
    );
    assert_eq!(prettify_model_id("o3-mini"), "O3 Mini");
    // Vowel-less short segments read as acronyms.
    assert_eq!(prettify_model_id("glm-4.6"), "GLM 4.6");
    assert_eq!(prettify_model_id("qwq-32b"), "QWQ 32B");
    // Parameter sizes are uppercased.
    assert_eq!(prettify_model_id("llama-3.3-70b"), "Llama 3.3 70B");
    assert_eq!(prettify_model_id("mixtral-8x7b"), "Mixtral 8X7B");
    // Long digit runs (snapshot dates) are dropped.
    assert_eq!(
        prettify_model_id("claude-fable-5-20260101"),
        "Claude Fable 5"
    );
    // Placeholders and slashed ids pass through untouched.
    assert_eq!(prettify_model_id("loading session…"), "loading session…");
    assert_eq!(
        prettify_model_id("deepseek/deepseek-chat"),
        "deepseek/deepseek-chat"
    );
    // Degenerate inputs survive.
    assert_eq!(prettify_model_id(""), "");
    assert_eq!(prettify_model_id("-"), "-");
}

#[test]
fn header_model_display_name_sweeps_real_model_catalog() {
    // End-to-end through shorten_model_name + format_model_name +
    // prettify_model_id, over the model ids jcode actually routes.
    let cases = [
        // Anthropic
        ("claude-opus-4-5-20251101", "Claude 4.5 Opus"),
        ("claude-opus-4.6", "Claude 4.6 Opus"),
        ("claude-opus-4-8", "Claude 4.8 Opus"),
        ("claude-sonnet-4-5", "Claude 4.5 Sonnet"),
        ("claude-sonnet-4", "Claude 4 Sonnet"),
        ("claude-3-5-sonnet-latest", "Claude 3.5 Sonnet"),
        ("claude-haiku-4-5", "Claude 4.5 Haiku"),
        ("claude-fable-5", "Claude Fable 5"),
        // OpenAI
        ("gpt-5.2-codex", "GPT-5.2 Codex"),
        ("gpt-5.1-codex-max", "GPT-5.1 Codex Max"),
        ("gpt-5.3-codex-spark", "GPT-5.3 Codex Spark"),
        ("gpt-5-mini", "GPT-5 Mini"),
        ("gpt-5.1-chat-latest", "GPT-5.1 Chat Latest"),
        ("gpt-4o", "GPT-4o"),
        ("gpt-4o-mini", "GPT-4o Mini"),
        ("gpt-oss-120b", "GPT OSS 120B"),
        ("o3-mini", "O3 Mini"),
        ("o4-mini", "O4 Mini"),
        // Google
        ("gemini-3-pro-preview", "Gemini 3 Pro Preview"),
        ("gemini-2.5-flash", "Gemini 2.5 Flash"),
        // xAI / Moonshot / Zhipu / DeepSeek / Minimax
        ("grok-code-fast-1", "Grok Code Fast 1"),
        ("kimi-k2.5", "Kimi K2.5"),
        ("kimi-k2p5-turbo", "Kimi K2p5 Turbo"),
        ("glm-4.6", "GLM 4.6"),
        ("deepseek-v4-flash", "Deepseek V4 Flash"),
        ("minimax-m2.7", "Minimax M2.7"),
        // Meta / Mistral / Qwen / community
        ("llama-3.3-70b", "Llama 3.3 70B"),
        ("mixtral-8x7b", "Mixtral 8X7B"),
        ("devstral-medium-2507", "Devstral Medium 2507"),
        ("qwen3-coder-plus", "Qwen3 Coder Plus"),
        ("composer-1.5", "Composer 1.5"),
        ("llama-3.1-8b-instant", "Llama 3.1 8B Instant"),
    ];
    for (input, expected) in cases {
        assert_eq!(
            header_model_display_name(input, ""),
            expected,
            "model id {input:?}"
        );
    }

    // Slashed ids keep the provider label form.
    assert_eq!(
        header_model_display_name("deepseek/deepseek-chat", "OpenRouter"),
        "OpenRouter: deepseek/deepseek-chat"
    );
    // Placeholders pass through untouched.
    assert_eq!(
        header_model_display_name("loading session…", ""),
        "loading session…"
    );
    assert_eq!(header_model_display_name("connected", ""), "Connected");
}

#[test]
fn configured_auth_count_includes_non_model_auth_surfaces() {
    let auth = AuthStatus {
        jcode: AuthState::Available,
        anthropic: ProviderAuth {
            state: AuthState::Expired,
            has_oauth: true,
            oauth_state: AuthState::Expired,
            has_api_key: false,
        },
        azure: AuthState::Available,
        google: AuthState::Available,
        ..AuthStatus::default()
    };

    assert_eq!(configured_auth_count(&auth), 4);
}

#[test]
fn header_provider_auth_tag_reports_active_credential_for_openai() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    let auth = AuthStatus {
        openai: AuthState::Available,
        openai_has_oauth: true,
        openai_has_api_key: true,
        ..AuthStatus::default()
    };

    // Auto mode prefers OAuth; the tag must report only the credential in
    // use (the auth inventory line carries the "both configured" detail).
    assert_eq!(
        header_provider_auth_tag("openai", &auth, ActiveCredentialOverrides::default()),
        "oauth"
    );
    if let Some(value) = prev {
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", value);
    }
}

#[test]
fn header_provider_auth_tag_prefers_app_resolved_credential_over_env() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");
    // The TUI client usually does not inherit JCODE_RUNTIME_PROVIDER, so the
    // env heuristic would answer "oauth" here; the app's resolution must win.
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    let both = AuthStatus {
        anthropic: ProviderAuth {
            // `state` must be set alongside the credential booleans:
            // `build_auth_status_lines` filters `NotConfigured` providers out
            // and falls back to the full "no credentials" list (issue #654).
            state: AuthState::Available,
            has_oauth: true,
            oauth_state: AuthState::Available,
            has_api_key: true,
        },
        ..AuthStatus::default()
    };
    let overrides = ActiveCredentialOverrides {
        anthropic: Some(crate::auth::ActiveCredential::ApiKey),
        openai: None,
    };
    assert_eq!(
        header_provider_auth_tag("anthropic", &both, overrides),
        "api-key"
    );
    if let Some(value) = prev {
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", value);
    }
}

#[test]
fn header_provider_auth_tag_honors_runtime_selection_and_oauth_first() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");

    let both = AuthStatus {
        anthropic: ProviderAuth {
            has_oauth: true,
            has_api_key: true,
            ..Default::default()
        },
        ..AuthStatus::default()
    };

    // Explicit API-key selection wins even when OAuth is available.
    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "claude-api");
    assert_eq!(
        header_provider_auth_tag("anthropic", &both, ActiveCredentialOverrides::default()),
        "api-key"
    );

    // Explicit OAuth selection.
    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "claude");
    assert_eq!(
        header_provider_auth_tag("anthropic", &both, ActiveCredentialOverrides::default()),
        "oauth"
    );

    // Auto (unset) prefers OAuth when both credentials are present.
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    assert_eq!(
        header_provider_auth_tag("anthropic", &both, ActiveCredentialOverrides::default()),
        "oauth"
    );

    // The "claude" display name resolves to the same Anthropic tagging.
    assert_eq!(
        header_provider_auth_tag("claude", &both, ActiveCredentialOverrides::default()),
        "oauth"
    );
    crate::env::set_var("JCODE_RUNTIME_PROVIDER", "claude-api");
    assert_eq!(
        header_provider_auth_tag("claude", &both, ActiveCredentialOverrides::default()),
        "api-key"
    );
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");

    // Auto falls back to the API key when no OAuth credential exists.
    let api_only = AuthStatus {
        anthropic: ProviderAuth {
            has_oauth: false,
            has_api_key: true,
            ..Default::default()
        },
        ..AuthStatus::default()
    };
    assert_eq!(
        header_provider_auth_tag("anthropic", &api_only, ActiveCredentialOverrides::default()),
        "api-key"
    );

    if let Some(value) = prev {
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", value);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    }
}

#[test]
fn build_persistent_header_prefers_configured_model_during_remote_connect() {
    let _guard = crate::storage::lock_test_env();
    let prev_model = jcode_env::var_os("JCODE_MODEL");
    let prev_provider = jcode_env::var_os("JCODE_PROVIDER");
    crate::env::set_var("JCODE_MODEL", "gpt-5.4");
    crate::env::set_var("JCODE_PROVIDER", "openai");

    let app = crate::tui::app::App::new_for_remote(None);
    let lines = build_persistent_header(&app, 80);
    let rendered = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect::<String>();

    assert!(rendered.contains("GPT-5.4"));
    assert!(!rendered.contains("connecting to server…"));

    if let Some(prev_model) = prev_model {
        crate::env::set_var("JCODE_MODEL", prev_model);
    } else {
        crate::env::remove_var("JCODE_MODEL");
    }
    if let Some(prev_provider) = prev_provider {
        crate::env::set_var("JCODE_PROVIDER", prev_provider);
    } else {
        crate::env::remove_var("JCODE_PROVIDER");
    }
}

#[test]
fn build_header_lines_omits_placeholder_provider_label_when_unknown() {
    // Reads model/provider env-derived state: without the env lock, the
    // sibling test that sets JCODE_MODEL=gpt-5.4 mid-flight leaks into this
    // render and the "loading session…" placeholder never appears. The
    // startup-phase label is also only rendered when no model hint is
    // known, so neutralize JCODE_MODEL/JCODE_PROVIDER for the duration
    // ("unknown" also suppresses the shared test home's config
    // default_model fallback, which another test may have persisted).
    let _guard = crate::storage::lock_test_env();
    let prev_model = jcode_env::var_os("JCODE_MODEL");
    let prev_provider = jcode_env::var_os("JCODE_PROVIDER");
    crate::env::set_var("JCODE_MODEL", "unknown");
    crate::env::remove_var("JCODE_PROVIDER");

    let mut app = crate::tui::app::App::new_for_remote(None);
    app.set_remote_startup_phase(crate::tui::app::RemoteStartupPhase::LoadingSession);

    // The model line lives in the persistent header now; the startup phase
    // label renders there without a bogus "(unknown)" provider tag.
    let lines = build_persistent_header(&app, 80);
    let rendered = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect::<String>();

    if let Some(prev_model) = prev_model {
        crate::env::set_var("JCODE_MODEL", prev_model);
    } else {
        crate::env::remove_var("JCODE_MODEL");
    }
    if let Some(prev_provider) = prev_provider {
        crate::env::set_var("JCODE_PROVIDER", prev_provider);
    } else {
        crate::env::remove_var("JCODE_PROVIDER");
    }

    assert!(rendered.contains("loading session…"), "{rendered}");
    assert!(!rendered.contains("(unknown)"));
    assert!(!rendered.contains("(remote)"));
}

#[test]
fn build_header_lines_hides_secondary_placeholder_during_brief_connecting_phase() {
    // Same env sensitivity as the placeholder test above: JCODE_MODEL /
    // JCODE_PROVIDER mutations from sibling tests change what renders.
    let _guard = crate::storage::lock_test_env();
    let app = crate::tui::app::App::new_for_remote(None);

    let lines = build_header_lines(&app, 80);
    let rendered = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect::<String>();

    assert!(
        !rendered.contains("connecting to server…"),
        "brief connecting placeholder should not render the secondary detail line"
    );
    assert!(!rendered.contains("(remote)"));
}

#[test]
fn format_model_name_labels_slashed_models_with_active_provider() {
    // Regression for issue #329: a NVIDIA NIM model must be labeled with the
    // active provider's display name, not the fixed "OpenRouter" aggregator.
    assert_eq!(
        format_model_name("nvidia/nemotron-3-super-120b-a12b", "NVIDIA NIM"),
        "NVIDIA NIM: nvidia/nemotron-3-super-120b-a12b"
    );
    // The public aggregator still reads "OpenRouter".
    assert_eq!(
        format_model_name("anthropic/claude-sonnet-4", "OpenRouter"),
        "OpenRouter: anthropic/claude-sonnet-4"
    );
    // Missing provider name falls back to "OpenRouter" rather than an empty label.
    assert_eq!(
        format_model_name("deepseek/deepseek-chat", ""),
        "OpenRouter: deepseek/deepseek-chat"
    );
    // Non-slashed models are unaffected by the provider label.
    assert_eq!(
        format_model_name("claude-opus-4-6", "OpenRouter"),
        "Claude Opus"
    );
}
