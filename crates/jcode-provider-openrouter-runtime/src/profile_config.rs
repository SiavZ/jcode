// Purpose: Resolve profile overrides and select authentication for catalog and chat requests.
// Invariants: Validate environment names and base URLs and resolve dynamic tokens at request time.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// ├── external: anyhow [runtime]
// └── external: reqwest [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// └── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
use super::*;

pub(super) fn trimmed_env(key: &str) -> Option<String> {
    let Ok(value) = jcode_env::var(key) else {
        return None;
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn explicit_openrouter_runtime_configured() -> bool {
    [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
    ]
    .iter()
    .any(|var| jcode_env::var_os(var).is_some())
}

pub(super) fn autodetected_openai_compatible_profile()
-> Option<jcode_base::provider_catalog::ResolvedOpenAiCompatibleProfile> {
    if explicit_openrouter_runtime_configured() {
        return None;
    }

    if load_api_key_from_env_or_config(DEFAULT_API_KEY_NAME, DEFAULT_ENV_FILE).is_some() {
        return None;
    }

    let compat = resolve_openai_compatible_profile(OPENAI_COMPAT_PROFILE);
    if load_api_key_from_env_or_config(&compat.api_key_env, &compat.env_file).is_some() {
        return Some(compat);
    }

    // Check credentials first and only fully resolve (default-model ranking
    // reads each profile's cached catalog from disk) the profiles that match.
    // Resolving every profile up front was wasted work on every provider
    // construction, which the shared server pays on every new client session.
    let mut matches = openai_compatible_profiles()
        .iter()
        .filter(|profile| profile.id != OPENAI_COMPAT_PROFILE.id)
        .filter(|profile| {
            jcode_base::provider_catalog::openai_compatible_profile_is_configured(**profile)
        })
        .map(|profile| resolve_openai_compatible_profile(*profile))
        .collect::<Vec<_>>();

    if matches.len() == 1 {
        matches.pop()
    } else {
        None
    }
}

pub(super) fn configured_api_base() -> String {
    let raw = trimmed_env("JCODE_OPENROUTER_API_BASE")
        .or_else(|| autodetected_openai_compatible_profile().map(|profile| profile.api_base))
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string());
    normalize_api_base(&raw).unwrap_or_else(|| {
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_API_BASE '{}'; using {}",
            raw, DEFAULT_API_BASE
        ));
        DEFAULT_API_BASE.to_string()
    })
}

pub(super) fn configured_api_key_name() -> String {
    let raw = trimmed_env("JCODE_OPENROUTER_API_KEY_NAME")
        .or_else(|| autodetected_openai_compatible_profile().map(|profile| profile.api_key_env))
        .unwrap_or_else(|| DEFAULT_API_KEY_NAME.to_string());
    if is_safe_env_key_name(&raw) {
        raw
    } else {
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_API_KEY_NAME '{}'; using {}",
            raw, DEFAULT_API_KEY_NAME
        ));
        DEFAULT_API_KEY_NAME.to_string()
    }
}

pub(super) fn configured_env_file_name() -> String {
    let raw = trimmed_env("JCODE_OPENROUTER_ENV_FILE")
        .or_else(|| autodetected_openai_compatible_profile().map(|profile| profile.env_file))
        .unwrap_or_else(|| DEFAULT_ENV_FILE.to_string());
    if is_safe_env_file_name(&raw) {
        raw
    } else {
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_ENV_FILE '{}'; using {}",
            raw, DEFAULT_ENV_FILE
        ));
        DEFAULT_ENV_FILE.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthHeaderMode {
    AuthorizationBearer,
    ApiKey,
}

fn configured_auth_header_mode() -> AuthHeaderMode {
    let Some(raw) = trimmed_env("JCODE_OPENROUTER_AUTH_HEADER").map(|v| v.to_ascii_lowercase())
    else {
        return AuthHeaderMode::AuthorizationBearer;
    };

    match raw.as_str() {
        "authorization" | "authorization-bearer" | "bearer" => AuthHeaderMode::AuthorizationBearer,
        "api-key" | "apikey" => AuthHeaderMode::ApiKey,
        other => {
            jcode_base::logging::warn(&format!(
                "Ignoring invalid JCODE_OPENROUTER_AUTH_HEADER '{}'; expected authorization-bearer or api-key",
                other
            ));
            AuthHeaderMode::AuthorizationBearer
        }
    }
}

fn configured_auth_header_name() -> HeaderName {
    let raw =
        trimmed_env("JCODE_OPENROUTER_AUTH_HEADER_NAME").unwrap_or_else(|| "api-key".to_string());
    HeaderName::from_bytes(raw.as_bytes()).unwrap_or_else(|_| {
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_AUTH_HEADER_NAME '{}'; using api-key",
            raw
        ));
        HeaderName::from_static("api-key")
    })
}

fn configured_dynamic_bearer_provider() -> Option<String> {
    trimmed_env("JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER").map(|v| v.to_ascii_lowercase())
}

pub(super) fn configured_allow_no_auth() -> bool {
    trimmed_env("JCODE_OPENROUTER_ALLOW_NO_AUTH")
        .and_then(|raw| parse_env_bool(&raw))
        .or_else(|| {
            autodetected_openai_compatible_profile().and_then(|profile| {
                if profile.requires_api_key {
                    None
                } else {
                    Some(true)
                }
            })
        })
        .unwrap_or(false)
}

impl OpenRouterProvider {
    /// Check if OPENROUTER_API_KEY is available (env var or config file)
    pub fn has_credentials() -> bool {
        if matches!(
            configured_dynamic_bearer_provider().as_deref(),
            Some("azure")
        ) {
            return jcode_base::auth::azure::has_configuration();
        }
        if configured_allow_no_auth() {
            return true;
        }
        Self::get_api_key().is_some()
    }

    pub(super) fn resolve_auth() -> Result<ProviderAuth> {
        if let Some(provider) = configured_dynamic_bearer_provider() {
            return match provider.as_str() {
                "azure" => {
                    if jcode_base::auth::azure::has_configuration() {
                        Ok(ProviderAuth::AzureEntra {
                            label: "Azure OpenAI Entra ID".to_string(),
                        })
                    } else {
                        anyhow::bail!(
                            "Azure OpenAI is configured for Entra ID, but Azure settings are incomplete. Run `jcode login --provider azure`."
                        )
                    }
                }
                other => anyhow::bail!(
                    "Unsupported JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER '{}'.",
                    other
                ),
            };
        }

        if configured_allow_no_auth() {
            if let Some(api_key) = Self::get_api_key() {
                let key_name = configured_api_key_name();
                return Ok(match configured_auth_header_mode() {
                    AuthHeaderMode::AuthorizationBearer => ProviderAuth::AuthorizationBearer {
                        token: api_key,
                        label: key_name,
                    },
                    AuthHeaderMode::ApiKey => ProviderAuth::HeaderValue {
                        header_name: configured_auth_header_name(),
                        value: api_key,
                        label: key_name,
                    },
                });
            }
            return Ok(ProviderAuth::None {
                label: "local endpoint (no auth)".to_string(),
            });
        }

        let key_name = configured_api_key_name();
        let api_key = Self::get_api_key().ok_or_else(|| {
            let env_file = configured_env_file_name();
            let path = jcode_base::storage::app_config_dir()
                .map(|dir| dir.join(&env_file).display().to_string())
                .unwrap_or_else(|_| env_file.clone());
            anyhow::anyhow!("{} not found in environment or {}", key_name, path)
        })?;

        Ok(match configured_auth_header_mode() {
            AuthHeaderMode::AuthorizationBearer => ProviderAuth::AuthorizationBearer {
                token: api_key,
                label: key_name,
            },
            AuthHeaderMode::ApiKey => ProviderAuth::HeaderValue {
                header_name: configured_auth_header_name(),
                value: api_key,
                label: key_name,
            },
        })
    }

    /// Get API key from environment or config file
    pub(super) fn get_api_key() -> Option<String> {
        let key_name = configured_api_key_name();
        let env_file = configured_env_file_name();
        jcode_base::provider_catalog::load_runtime_api_key(&key_name, &env_file)
    }
}

impl ProviderAuth {
    pub(super) async fn apply(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder> {
        match self {
            Self::AuthorizationBearer { token, .. } => Ok(req.bearer_auth(token)),
            Self::HeaderValue {
                header_name, value, ..
            } => Ok(req.header(header_name, value)),
            Self::AzureEntra { .. } => {
                let token = jcode_base::auth::azure::get_bearer_token().await?;
                Ok(req.bearer_auth(token))
            }
            Self::GrokCli { .. } => {
                let token = jcode_base::auth::grok_build::bearer_token(false).await?;
                let mut req = req.bearer_auth(token);
                for (name, value) in jcode_base::auth::grok_build::chat_proxy_identity_headers() {
                    req = req.header(name, value);
                }
                Ok(req)
            }
            Self::None { .. } => Ok(req),
        }
    }

    pub(super) fn label(&self) -> &str {
        match self {
            Self::AuthorizationBearer { label, .. } => label,
            Self::HeaderValue { label, .. } => label,
            Self::AzureEntra { label } => label,
            Self::GrokCli { label } => label,
            Self::None { label } => label,
        }
    }
}
