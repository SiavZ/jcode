//! Purpose: Assess login providers from their credential sources, validation history and refresh records.
//! Invariants: Provider-specific login targets take precedence over shared state keys. Only successful smoke checks promote available credentials to request or deployment readiness.
//! Outbound module/file tree:
//! crates/jcode-base/src/auth/status_assessment.rs
//! ├── crates/jcode-base/src/auth/azure.rs
//! ├── crates/jcode-base/src/auth/credential_sources.rs
//! ├── crates/jcode-base/src/auth/refresh_state.rs
//! ├── crates/jcode-base/src/auth/status_detail.rs
//! ├── crates/jcode-base/src/auth/status_lookup.rs
//! ├── crates/jcode-base/src/auth/status_types.rs
//! ├── crates/jcode-base/src/auth/validation.rs
//! ├── crates/jcode-base/src/provider/bedrock.rs
//! ├── crates/jcode-base/src/provider_catalog.rs
//! └── crates/jcode-base/src/subscription_catalog.rs
//! Inbound consuming file tree:
//! crates/jcode-base/src/auth/status_assessment.rs
//! ├── crates/jcode-base/src/auth/mod.rs
//! ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
//! ├── crates/jcode-base/src/auth/tests/login_sources.rs
//! └── crates/jcode-base/src/auth/tests/provider_status.rs
use super::credential_sources::*;
use super::{
    AuthCredentialSource, AuthExpiryConfidence, AuthReadinessLevel, AuthRefreshSupport, AuthState,
    AuthStatus, AuthValidationMethod, ProviderAuthAssessment, summarize_sources,
};
use crate::provider_catalog::{LoginProviderAuthStateKey, LoginProviderDescriptor};

fn auth_readiness_for_provider(
    provider: LoginProviderDescriptor,
    state: AuthState,
    last_validation: Option<&crate::auth::validation::ProviderValidationRecord>,
) -> AuthReadinessLevel {
    match state {
        AuthState::NotConfigured => AuthReadinessLevel::None,
        AuthState::Expired => AuthReadinessLevel::CredentialPresent,
        AuthState::Available => {
            if last_validation.and_then(|record| record.provider_smoke_ok) == Some(true) {
                return model_smoke_readiness_for_provider(provider);
            }

            available_provider_base_readiness(provider)
        }
    }
}

fn available_provider_base_readiness(provider: LoginProviderDescriptor) -> AuthReadinessLevel {
    match provider.target {
        crate::provider_catalog::LoginProviderTarget::Claude
        | crate::provider_catalog::LoginProviderTarget::OpenAi
        | crate::provider_catalog::LoginProviderTarget::Copilot
        | crate::provider_catalog::LoginProviderTarget::Gemini
        | crate::provider_catalog::LoginProviderTarget::Antigravity
        | crate::provider_catalog::LoginProviderTarget::Google => AuthReadinessLevel::Authenticated,
        _ => AuthReadinessLevel::CredentialPresent,
    }
}

fn model_smoke_readiness_for_provider(provider: LoginProviderDescriptor) -> AuthReadinessLevel {
    match provider.target {
        // Azure model names are deployment IDs. A successful smoke call proves the
        // resource, auth, and selected deployment all work together.
        crate::provider_catalog::LoginProviderTarget::Azure => AuthReadinessLevel::DeploymentValid,
        _ => AuthReadinessLevel::RequestValid,
    }
}

impl AuthStatus {
    pub fn assessment_for_provider(
        &self,
        provider: LoginProviderDescriptor,
    ) -> ProviderAuthAssessment {
        let state = self.state_for_provider(provider);
        let method_detail = self.method_detail_for_provider(provider);
        let last_validation = crate::auth::validation::get(provider.id);
        let last_refresh = crate::auth::refresh_state::get(provider.id);

        let (
            credential_source,
            credential_source_detail,
            expiry_confidence,
            refresh_support,
            validation_method,
        ) = match provider.target {
            crate::provider_catalog::LoginProviderTarget::AutoImport => (
                if Self::has_any_untrusted_external_auth() {
                    AuthCredentialSource::TrustedExternalFile
                } else {
                    AuthCredentialSource::None
                },
                if Self::has_any_untrusted_external_auth() {
                    "untrusted external auth sources detected".to_string()
                } else {
                    "none detected".to_string()
                },
                AuthExpiryConfidence::Unknown,
                AuthRefreshSupport::ExternalManaged,
                AuthValidationMethod::TrustedImportScan,
            ),
            crate::provider_catalog::LoginProviderTarget::Jcode => {
                let (source, detail) = summarize_sources(vec![
                    env_source(crate::subscription_catalog::JCODE_API_KEY_ENV),
                    config_source(
                        crate::subscription_catalog::JCODE_API_KEY_ENV,
                        crate::subscription_catalog::JCODE_ENV_FILE,
                        "~/.config/jcode/jcode-subscription.env",
                    ),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::NotApplicable,
                    AuthRefreshSupport::NotApplicable,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::OpenRouter => {
                let (source, detail) = summarize_sources(vec![
                    env_source("OPENROUTER_API_KEY"),
                    config_source(
                        "OPENROUTER_API_KEY",
                        "openrouter.env",
                        "~/.config/jcode/openrouter.env",
                    ),
                    external_api_key_source("OPENROUTER_API_KEY"),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::NotApplicable,
                    AuthRefreshSupport::NotApplicable,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::OpenAiApiKey => {
                let (source, detail) = summarize_sources(vec![
                    env_source("OPENAI_API_KEY"),
                    config_source("OPENAI_API_KEY", "openai.env", "~/.config/jcode/openai.env"),
                    external_api_key_source("OPENAI_API_KEY"),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::NotApplicable,
                    AuthRefreshSupport::NotApplicable,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::ClaudeApiKey => {
                // The Anthropic API key is most commonly stored in the app
                // config file (`~/.config/jcode/anthropic.env`), *not* an env
                // var and *not* `~/.jcode/auth.json` (which holds the separate
                // OAuth accounts). List every place it can live so the real
                // source is always discoverable instead of looking "absent".
                let (source, detail) = summarize_sources(vec![
                    env_source("ANTHROPIC_API_KEY"),
                    config_source(
                        "ANTHROPIC_API_KEY",
                        "anthropic.env",
                        "~/.config/jcode/anthropic.env",
                    ),
                    external_api_key_source("ANTHROPIC_API_KEY"),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::NotApplicable,
                    AuthRefreshSupport::NotApplicable,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::Azure => {
                let (source, detail) = summarize_sources(vec![
                    azure_entra_source(),
                    env_source(crate::auth::azure::API_KEY_ENV),
                    config_source(
                        crate::auth::azure::API_KEY_ENV,
                        crate::auth::azure::ENV_FILE,
                        "~/.config/jcode/azure-openai.env",
                    ),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::ConfigurationOnly,
                    if crate::auth::azure::uses_entra_id() {
                        AuthRefreshSupport::Automatic
                    } else {
                        AuthRefreshSupport::NotApplicable
                    },
                    AuthValidationMethod::ConfigurationCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::Bedrock => {
                let (source, detail) = summarize_sources(vec![
                    env_source(crate::provider::bedrock::API_KEY_ENV),
                    config_source(
                        crate::provider::bedrock::API_KEY_ENV,
                        crate::provider::bedrock::ENV_FILE,
                        "~/.config/jcode/bedrock.env",
                    ),
                    env_source("AWS_PROFILE"),
                    env_source("JCODE_BEDROCK_PROFILE"),
                    env_source("AWS_ACCESS_KEY_ID"),
                ]);
                (
                    source,
                    detail,
                    AuthExpiryConfidence::Unknown,
                    AuthRefreshSupport::ExternalManaged,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::ClaudeCode => (
                if state == AuthState::Available {
                    AuthCredentialSource::LocalCliSession
                } else {
                    AuthCredentialSource::None
                },
                if state == AuthState::Available {
                    "Claude Code CLI login (credential remains owned by Claude Code)".to_string()
                } else {
                    "Claude Code CLI unavailable".to_string()
                },
                AuthExpiryConfidence::Unknown,
                AuthRefreshSupport::ExternalManaged,
                AuthValidationMethod::CommandProbe,
            ),
            crate::provider_catalog::LoginProviderTarget::GrokBuild => (
                if state == AuthState::Available {
                    AuthCredentialSource::LocalCliSession
                } else {
                    AuthCredentialSource::None
                },
                if state == AuthState::Available {
                    "Grok CLI OIDC session in $GROK_HOME/auth.json".to_string()
                } else {
                    "Grok Build subscription login not configured".to_string()
                },
                AuthExpiryConfidence::Unknown,
                AuthRefreshSupport::Automatic,
                AuthValidationMethod::PresenceCheck,
            ),
            crate::provider_catalog::LoginProviderTarget::OpenAiCompatible(profile)
                if profile.id == "muse-subscription" =>
            {
                (
                    if state == AuthState::Available {
                        AuthCredentialSource::JcodeManagedFile
                    } else {
                        AuthCredentialSource::None
                    },
                    "Jcode-managed Muse device login, separate from Muse CLI and pay-as-you-go keys".to_string(),
                    AuthExpiryConfidence::Unknown,
                    AuthRefreshSupport::Conditional,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            crate::provider_catalog::LoginProviderTarget::OpenAiCompatible(profile) => {
                // Prefer the active named config profile's credential location
                // (set via `--provider-profile`) over the built-in profile env
                // so the reported source matches what runtime actually uses (#402).
                let (source, detail) = if let Some((key_env, env_file)) =
                    crate::provider_catalog::active_named_provider_profile_credential_source()
                {
                    summarize_sources(vec![
                        env_source(&key_env),
                        config_source(&key_env, &env_file, format!("~/.config/jcode/{}", env_file)),
                        external_api_key_source(&key_env),
                    ])
                } else {
                    let resolved =
                        crate::provider_catalog::resolve_openai_compatible_profile(profile);
                    summarize_sources(vec![
                        env_source(&resolved.api_key_env),
                        config_source(
                            &resolved.api_key_env,
                            &resolved.env_file,
                            format!("~/.config/jcode/{}", resolved.env_file),
                        ),
                        external_api_key_source(&resolved.api_key_env),
                    ])
                };
                (
                    source,
                    detail,
                    AuthExpiryConfidence::NotApplicable,
                    AuthRefreshSupport::NotApplicable,
                    AuthValidationMethod::PresenceCheck,
                )
            }
            _ => assessment_for_key(self, provider.auth_state_key, state),
        };

        ProviderAuthAssessment {
            state,
            readiness: auth_readiness_for_provider(provider, state, last_validation.as_ref()),
            method_detail,
            credential_source,
            credential_source_detail,
            expiry_confidence,
            refresh_support,
            validation_method,
            last_validation,
            last_refresh,
        }
    }
}

fn assessment_for_key(
    status: &AuthStatus,
    key: LoginProviderAuthStateKey,
    state: AuthState,
) -> (
    AuthCredentialSource,
    String,
    AuthExpiryConfidence,
    AuthRefreshSupport,
    AuthValidationMethod,
) {
    match key {
        // The Claude/OpenAI rows that reach here are the OAuth/subscription
        // login providers; their API-key counterparts (`anthropic-api`,
        // `openai-api`) attribute sources separately via their
        // `LoginProviderTarget` arms. Describe only the OAuth credential here so
        // an API key never makes the OAuth row look configured (or vice versa).
        LoginProviderAuthStateKey::Anthropic => {
            let (source, detail) = summarize_sources(vec![anthropic_oauth_source(status)]);
            (
                source,
                detail,
                if status.anthropic.has_oauth {
                    AuthExpiryConfidence::Exact
                } else {
                    AuthExpiryConfidence::Unknown
                },
                if status.anthropic.has_oauth {
                    AuthRefreshSupport::Automatic
                } else {
                    AuthRefreshSupport::Unknown
                },
                if status.anthropic.has_oauth {
                    AuthValidationMethod::TimestampCheck
                } else {
                    AuthValidationMethod::PresenceCheck
                },
            )
        }
        LoginProviderAuthStateKey::OpenAi => {
            let (source, detail) = summarize_sources(vec![openai_oauth_source(status)]);
            (
                source,
                detail,
                if status.openai_has_oauth {
                    AuthExpiryConfidence::Exact
                } else {
                    AuthExpiryConfidence::Unknown
                },
                if status.openai_has_oauth {
                    AuthRefreshSupport::Automatic
                } else {
                    AuthRefreshSupport::Unknown
                },
                if status.openai_has_oauth {
                    AuthValidationMethod::TimestampCheck
                } else {
                    AuthValidationMethod::PresenceCheck
                },
            )
        }
        LoginProviderAuthStateKey::Copilot => {
            let (source, detail) = summarize_sources(vec![copilot_source()]);
            (
                source,
                detail,
                if state == AuthState::Available {
                    AuthExpiryConfidence::PresenceOnly
                } else {
                    AuthExpiryConfidence::Unknown
                },
                AuthRefreshSupport::ManualRelogin,
                AuthValidationMethod::CompositeProbe,
            )
        }
        LoginProviderAuthStateKey::Antigravity => {
            let (source, detail) = summarize_sources(vec![antigravity_source()]);
            (
                source,
                detail,
                AuthExpiryConfidence::PresenceOnly,
                AuthRefreshSupport::ManualRelogin,
                AuthValidationMethod::CompositeProbe,
            )
        }
        LoginProviderAuthStateKey::Gemini => {
            let (source, detail) = summarize_sources(vec![gemini_source()]);
            (
                source,
                detail,
                if state == AuthState::NotConfigured {
                    AuthExpiryConfidence::Unknown
                } else {
                    AuthExpiryConfidence::Exact
                },
                AuthRefreshSupport::Automatic,
                AuthValidationMethod::TimestampCheck,
            )
        }
        LoginProviderAuthStateKey::Cursor => {
            let (source, detail) = summarize_sources(vec![cursor_source()]);
            (
                source,
                detail,
                if state == AuthState::Available {
                    AuthExpiryConfidence::PresenceOnly
                } else {
                    AuthExpiryConfidence::Unknown
                },
                AuthRefreshSupport::Conditional,
                AuthValidationMethod::CompositeProbe,
            )
        }
        LoginProviderAuthStateKey::ClaudeCode => (
            if state == AuthState::Available {
                AuthCredentialSource::LocalCliSession
            } else {
                AuthCredentialSource::None
            },
            if state == AuthState::Available {
                "Claude Code CLI login".to_string()
            } else {
                "Claude Code CLI unavailable".to_string()
            },
            AuthExpiryConfidence::Unknown,
            AuthRefreshSupport::ExternalManaged,
            AuthValidationMethod::CommandProbe,
        ),
        LoginProviderAuthStateKey::GrokBuild => (
            if state == AuthState::Available {
                AuthCredentialSource::LocalCliSession
            } else {
                AuthCredentialSource::None
            },
            if state == AuthState::Available {
                "Grok CLI OIDC session".to_string()
            } else {
                "Grok Build subscription login not configured".to_string()
            },
            AuthExpiryConfidence::Unknown,
            AuthRefreshSupport::Automatic,
            AuthValidationMethod::PresenceCheck,
        ),
        LoginProviderAuthStateKey::Google => {
            let (source, detail) = summarize_sources(vec![google_source()]);
            (
                source,
                detail,
                if state == AuthState::NotConfigured {
                    AuthExpiryConfidence::Unknown
                } else {
                    AuthExpiryConfidence::Exact
                },
                AuthRefreshSupport::Automatic,
                AuthValidationMethod::TimestampCheck,
            )
        }
        LoginProviderAuthStateKey::Jcode
        | LoginProviderAuthStateKey::Azure
        | LoginProviderAuthStateKey::Bedrock
        | LoginProviderAuthStateKey::OpenRouterLike
        | LoginProviderAuthStateKey::ExternalImport => (
            AuthCredentialSource::None,
            "not configured".to_string(),
            AuthExpiryConfidence::Unknown,
            AuthRefreshSupport::Unknown,
            AuthValidationMethod::Unknown,
        ),
    }
}
