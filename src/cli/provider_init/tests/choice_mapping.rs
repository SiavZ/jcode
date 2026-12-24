// Purpose: Check choice names, profile mapping and login provider mapping.
// Invariants: The login provider table covers every catalog provider.
// Outbound module/file tree:
// src/cli/provider_init/tests/choice_mapping.rs
// ├── crates/jcode-base/src/auth/integration.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: clap [test]
// ├── external: std [test]
// └── src/cli/provider_init_tests.rs
use super::*;
use crate::provider_catalog;
use std::collections::HashSet;

#[test]
#[allow(deprecated)]
fn test_provider_choice_arg_values() {
    assert_eq!(ProviderChoice::Jcode.as_arg_value(), "jcode");
    assert_eq!(ProviderChoice::Claude.as_arg_value(), "claude");
    assert_eq!(ProviderChoice::AnthropicApi.as_arg_value(), "anthropic-api");
    assert_eq!(ProviderChoice::Openai.as_arg_value(), "openai");
    assert_eq!(ProviderChoice::OpenaiApi.as_arg_value(), "openai-api");
    assert_eq!(ProviderChoice::Openrouter.as_arg_value(), "openrouter");
    assert_eq!(ProviderChoice::Bedrock.as_arg_value(), "bedrock");
    assert_eq!(ProviderChoice::Azure.as_arg_value(), "azure");
    assert_eq!(ProviderChoice::Opencode.as_arg_value(), "opencode");
    assert_eq!(ProviderChoice::OpencodeGo.as_arg_value(), "opencode-go");
    assert_eq!(ProviderChoice::Zai.as_arg_value(), "zai");
    assert_eq!(ProviderChoice::Groq.as_arg_value(), "groq");
    assert_eq!(ProviderChoice::Mistral.as_arg_value(), "mistral");
    assert_eq!(ProviderChoice::Perplexity.as_arg_value(), "perplexity");
    assert_eq!(ProviderChoice::TogetherAi.as_arg_value(), "togetherai");
    assert_eq!(ProviderChoice::Deepinfra.as_arg_value(), "deepinfra");
    assert_eq!(ProviderChoice::Fireworks.as_arg_value(), "fireworks");
    assert_eq!(ProviderChoice::Novita.as_arg_value(), "novita");
    assert_eq!(ProviderChoice::Minimax.as_arg_value(), "minimax");
    assert_eq!(ProviderChoice::Xai.as_arg_value(), "xai");
    assert_eq!(ProviderChoice::GrokBuild.as_arg_value(), "grok-build");
    assert_eq!(ProviderChoice::ClaudeCode.as_arg_value(), "claude-code");
    assert_eq!(
        login_provider_for_choice(&ProviderChoice::ClaudeCode).map(|provider| provider.id),
        Some("claude-code")
    );
    assert_eq!(ProviderChoice::XiaomiMimo.as_arg_value(), "xiaomi-mimo");
    assert_eq!(ProviderChoice::MetaMuse.as_arg_value(), "meta-muse");
    assert_eq!(
        ProviderChoice::MuseSubscription.as_arg_value(),
        "muse-subscription"
    );
    assert_eq!(ProviderChoice::Celeris.as_arg_value(), "celeris");
    assert_eq!(ProviderChoice::Lmstudio.as_arg_value(), "lmstudio");
    assert_eq!(ProviderChoice::Ollama.as_arg_value(), "ollama");
    assert_eq!(ProviderChoice::Chutes.as_arg_value(), "chutes");
    assert_eq!(ProviderChoice::Cerebras.as_arg_value(), "cerebras");
    assert_eq!(
        ProviderChoice::AlibabaCodingPlan.as_arg_value(),
        "alibaba-coding-plan"
    );
    assert_eq!(
        ProviderChoice::OpenaiCompatible.as_arg_value(),
        "openai-compatible"
    );
    assert_eq!(ProviderChoice::Cursor.as_arg_value(), "cursor");
    assert_eq!(ProviderChoice::Copilot.as_arg_value(), "copilot");
    assert_eq!(ProviderChoice::Gemini.as_arg_value(), "gemini");
    assert_eq!(ProviderChoice::Antigravity.as_arg_value(), "antigravity");
    assert_eq!(ProviderChoice::Google.as_arg_value(), "google");
    assert_eq!(ProviderChoice::Auto.as_arg_value(), "auto");
}

#[test]
fn novita_cli_aliases_select_the_builtin_profile() {
    use clap::ValueEnum;
    for input in ["novita", "novita-ai", "novita.ai"] {
        let choice = ProviderChoice::from_str(input, false).unwrap();
        assert_eq!(choice, ProviderChoice::Novita);
        assert_eq!(
            profile_for_choice(&choice),
            Some(provider_catalog::NOVITA_PROFILE)
        );
        assert_eq!(
            login_provider_for_choice(&choice),
            Some(provider_catalog::NOVITA_LOGIN_PROVIDER)
        );
    }
}

#[test]
fn choice_for_login_provider_round_trips_core_targets() {
    assert_eq!(
        choice_for_login_provider(provider_catalog::JCODE_LOGIN_PROVIDER),
        Some(ProviderChoice::Jcode)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::OPENROUTER_LOGIN_PROVIDER),
        Some(ProviderChoice::Openrouter)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::ANTHROPIC_API_LOGIN_PROVIDER),
        Some(ProviderChoice::AnthropicApi)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::AZURE_LOGIN_PROVIDER),
        Some(ProviderChoice::Azure)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::CURSOR_LOGIN_PROVIDER),
        Some(ProviderChoice::Cursor)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::AUTO_IMPORT_LOGIN_PROVIDER),
        None
    );
}

#[test]
fn choice_for_login_provider_round_trips_openai_compatible_profiles() {
    assert_eq!(
        choice_for_login_provider(provider_catalog::OPENCODE_LOGIN_PROVIDER),
        Some(ProviderChoice::Opencode)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::LMSTUDIO_LOGIN_PROVIDER),
        Some(ProviderChoice::Lmstudio)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::OPENAI_COMPAT_LOGIN_PROVIDER),
        Some(ProviderChoice::OpenaiCompatible)
    );
    assert_eq!(
        choice_for_login_provider(provider_catalog::MUSE_SUBSCRIPTION_LOGIN_PROVIDER),
        Some(ProviderChoice::MuseSubscription)
    );
    assert_eq!(
        login_provider_for_choice(&ProviderChoice::MuseSubscription).map(|p| p.id),
        Some("muse-subscription")
    );
}

#[test]
fn login_provider_choice_table_round_trips_catalog_providers() {
    let mut seen_choices = HashSet::new();
    let mut reverse_mapped_provider_ids = HashSet::new();

    for (choice, provider) in login_provider_choice_mappings() {
        assert!(
            seen_choices.insert(choice.as_arg_value()),
            "duplicate provider choice mapping for {}",
            choice.as_arg_value()
        );
        assert_eq!(
            login_provider_for_choice(choice).map(|candidate| candidate.id),
            Some(provider.id),
            "choice {} should resolve to {}",
            choice.as_arg_value(),
            provider.id
        );

        if reverse_mapped_provider_ids.insert(provider.id) {
            assert_eq!(
                choice_for_login_provider(*provider),
                Some(*choice),
                "provider {} should reverse-map to {}",
                provider.id,
                choice.as_arg_value()
            );
        }
    }

    for provider in provider_catalog::login_providers() {
        if matches!(
            provider.target,
            provider_catalog::LoginProviderTarget::AutoImport
        ) {
            assert_eq!(choice_for_login_provider(*provider), None);
        } else {
            assert!(
                reverse_mapped_provider_ids.contains(provider.id),
                "provider {} is in the catalog but not the CLI choice table",
                provider.id
            );
        }
    }
}

#[test]
fn auth_integration_registry_matches_cli_choice_runtime_wiring() {
    for provider in provider_catalog::login_providers() {
        let integration = crate::auth::integration::auth_provider_integration(provider.id)
            .expect("catalog provider should have integration metadata");
        assert_eq!(integration.descriptor, *provider);

        if !matches!(
            provider.target,
            provider_catalog::LoginProviderTarget::AutoImport
        ) {
            assert!(
                choice_for_login_provider(*provider).is_some(),
                "provider {} is missing a CLI choice mapping",
                provider.id
            );
        }

        let status = auth::AuthStatus::default();
        let assessment = status.assessment_for_provider(*provider);
        assert!(
            !assessment.method_detail.is_empty(),
            "provider {} should have non-empty auth status method detail",
            provider.id
        );
    }
}
