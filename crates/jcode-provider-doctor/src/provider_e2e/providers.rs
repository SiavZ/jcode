// Purpose: Map native IDs to routing contracts, credential checks, runtime constructors and model preferences.
// Invariants: Keep provider-specific route prefixes and exclude empty, default and extended-context aliases from cheap-model selection.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
use super::wiring::WiringContract;

// === Generic native-runtime doctor =========================================
//
// Claude and Antigravity each have a bespoke `run_*_native_e2e` driver above
// because their credential/catalog stories are unusual (OAuth-vs-API-key mode
// pinning for Claude; Google project resolution + thought-signature replay for
// Antigravity). The remaining native-runtime providers (OpenAI OAuth, Gemini
// Code Assist, Cursor, GitHub Copilot, AWS Bedrock) share the same shape:
// resolve a credential, fetch the live catalog through the production runtime,
// then run the shared wiring + API probes. `run_generic_native_e2e` drives all
// of them from a single [`NativeProviderSpec`] so adding a provider is a small,
// declarative change rather than a copy of the ~200-line driver.

/// The native-runtime providers driven by the generic doctor (everything except
/// Claude and Antigravity, which keep their bespoke drivers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeProviderKind {
    OpenAi,
    Gemini,
    Cursor,
    Copilot,
    Bedrock,
    Jcode,
    Azure,
}

impl NativeProviderKind {
    /// Map a normalized auth-provider id to a generic native kind, if any.
    pub fn from_normalized(provider_id: &str) -> Option<Self> {
        match provider_id {
            "openai" => Some(Self::OpenAi),
            "gemini" => Some(Self::Gemini),
            "cursor" => Some(Self::Cursor),
            "copilot" => Some(Self::Copilot),
            "bedrock" => Some(Self::Bedrock),
            "jcode" => Some(Self::Jcode),
            "azure-openai" => Some(Self::Azure),
            _ => None,
        }
    }

    pub(super) fn spec(self) -> NativeProviderSpec {
        match self {
            Self::OpenAi => NativeProviderSpec {
                provider_id: "openai",
                label: "OpenAI",
                contract: WiringContract {
                    api_method: "openai-oauth".to_string(),
                    route_provider: "OpenAI".to_string(),
                    expected_runtime: "openai",
                    expected_namespace: None,
                    switch_prefix: "openai-oauth:".to_string(),
                },
                auth_source: "OpenAI ChatGPT OAuth / API key via auth.json",
                auth_env_key: None,
                login_hint: "jcode login --provider openai",
            },
            Self::Gemini => NativeProviderSpec {
                provider_id: "gemini",
                label: "Google Gemini",
                contract: WiringContract {
                    api_method: "code-assist-oauth".to_string(),
                    route_provider: "Gemini".to_string(),
                    expected_runtime: "gemini",
                    expected_namespace: None,
                    switch_prefix: "gemini:".to_string(),
                },
                auth_source: "Gemini Code Assist Google OAuth via gemini_oauth.json",
                auth_env_key: None,
                login_hint: "jcode login --provider gemini",
            },
            Self::Cursor => NativeProviderSpec {
                provider_id: "cursor",
                label: "Cursor",
                contract: WiringContract {
                    api_method: "cursor".to_string(),
                    route_provider: "Cursor".to_string(),
                    expected_runtime: "cursor",
                    expected_namespace: None,
                    switch_prefix: "cursor:".to_string(),
                },
                auth_source: "Cursor API key / CLI session via auth.json",
                auth_env_key: Some("CURSOR_API_KEY"),
                login_hint: "jcode login --provider cursor",
            },
            Self::Copilot => NativeProviderSpec {
                provider_id: "copilot",
                label: "GitHub Copilot",
                contract: WiringContract {
                    api_method: "copilot".to_string(),
                    route_provider: "Copilot".to_string(),
                    expected_runtime: "copilot",
                    expected_namespace: None,
                    switch_prefix: "copilot:".to_string(),
                },
                auth_source: "GitHub Copilot device-flow token via hosts.json",
                auth_env_key: None,
                login_hint: "jcode login --provider copilot",
            },
            Self::Bedrock => NativeProviderSpec {
                provider_id: "bedrock",
                label: "AWS Bedrock",
                contract: WiringContract {
                    api_method: "bedrock".to_string(),
                    route_provider: "AWS Bedrock".to_string(),
                    expected_runtime: "bedrock",
                    expected_namespace: None,
                    switch_prefix: "bedrock:".to_string(),
                },
                auth_source: "AWS Bedrock API key / AWS credentials",
                auth_env_key: Some("AWS_BEARER_TOKEN_BEDROCK"),
                login_hint: "jcode login --provider bedrock",
            },
            Self::Jcode => NativeProviderSpec {
                provider_id: "jcode",
                label: "Jcode Subscription",
                // The transport is OpenAI-compatible internally, but the public
                // route identity is the managed Jcode subscription. Model
                // switches use a bare model id so they stay on that runtime.
                contract: WiringContract {
                    api_method: jcode_base::subscription_catalog::JCODE_ROUTE_API_METHOD
                        .to_string(),
                    route_provider: jcode_base::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                        .to_string(),
                    expected_runtime: "jcode",
                    expected_namespace: None,
                    switch_prefix: String::new(),
                },
                auth_source: "Jcode subscription API key (JCODE_API_KEY)",
                auth_env_key: Some("JCODE_API_KEY"),
                login_hint: "jcode login --provider jcode",
            },
            Self::Azure => NativeProviderSpec {
                provider_id: "azure-openai",
                label: "Azure OpenAI",
                // Azure OpenAI reuses the OpenRouter transport (configured via
                // Azure env), so its routes carry the generic `openrouter`
                // api_method/label and switch with the `openrouter:` prefix while
                // keeping the `azure-openai` runtime identity.
                contract: WiringContract {
                    api_method: "openrouter".to_string(),
                    route_provider: "auto".to_string(),
                    expected_runtime: "azure-openai",
                    expected_namespace: None,
                    switch_prefix: "openrouter:".to_string(),
                },
                auth_source: "Azure OpenAI API key / Entra ID (AZURE_OPENAI_*)",
                auth_env_key: Some("AZURE_OPENAI_API_KEY"),
                login_hint: "jcode login --provider azure",
            },
        }
    }

    /// Build the production runtime for this provider, pinned to no model yet.
    /// Returns an error only when the runtime cannot be constructed at all (e.g.
    /// Copilot with no credential file); model selection happens later.
    pub(super) fn build_runtime(
        self,
    ) -> anyhow::Result<std::sync::Arc<dyn jcode_base::provider::Provider>> {
        use anyhow::Context as _;
        use jcode_base::provider::Provider;
        let runtime: std::sync::Arc<dyn Provider> = match self {
            Self::OpenAi => {
                let credentials =
                    jcode_base::auth::codex::load_credentials().unwrap_or_else(|_| {
                        jcode_base::auth::codex::CodexCredentials {
                            access_token: String::new(),
                            refresh_token: String::new(),
                            id_token: None,
                            account_id: None,
                            expires_at: None,
                        }
                    });
                std::sync::Arc::new(jcode_provider_openai_runtime::OpenAIProvider::new(
                    credentials,
                ))
            }
            Self::Gemini => {
                std::sync::Arc::new(jcode_provider_gemini_runtime::GeminiProvider::new())
            }
            Self::Cursor => {
                std::sync::Arc::new(jcode_provider_cursor_runtime::CursorCliProvider::new())
            }
            Self::Copilot => {
                // `new()` requires a loadable GitHub token; fall back to an empty
                // token so the offline tier can still construct the runtime for
                // its static catalog. Live tiers resolve the real credential
                // separately and fail with a clear message if it is missing.
                //
                // Disable the startup prefetch grace window: the runtime's
                // `complete` blocks on `wait_for_init`, which is only released by
                // `detect_tier_and_set_default` (run from `prefetch_models`). With
                // the default grace window the doctor's immediate prefetch returns
                // early without marking init done, so the live probes would hang.
                jcode_base::env::set_var("JCODE_COPILOT_PREFETCH_STARTUP_GRACE_MS", "0");
                let runtime = match jcode_provider_copilot_runtime::CopilotApiProvider::new() {
                    Ok(runtime) => runtime,
                    Err(_) => jcode_provider_copilot_runtime::CopilotApiProvider::new_with_token(
                        String::new(),
                    )?,
                };
                std::sync::Arc::new(runtime)
            }
            Self::Bedrock => {
                std::sync::Arc::new(jcode_base::provider::bedrock::BedrockProvider::new())
            }
            Self::Jcode => std::sync::Arc::new(jcode_base::provider::jcode::JcodeProvider::new()),
            Self::Azure => {
                // Azure OpenAI is the OpenRouter transport configured via Azure
                // env; apply that env (endpoint/key/header wiring) before building
                // so the runtime points at the user's Azure deployment.
                jcode_base::auth::azure::apply_runtime_env()
                    .context("apply Azure OpenAI runtime env")?;
                let runtime = jcode_provider_openrouter_runtime::OpenRouterProvider::new()
                    .context("construct Azure OpenAI (OpenRouter transport) runtime")?;
                // Azure exposes a single user-configured deployment rather than a
                // live catalog; pin the runtime to it so the catalog/picker
                // checks have a model to assert.
                if let Some(model) = jcode_base::auth::azure::load_model() {
                    runtime
                        .set_model(&model)
                        .context("select Azure OpenAI deployment")?;
                }
                std::sync::Arc::new(runtime)
            }
        };
        Ok(runtime)
    }

    /// Resolve (best-effort) the live credential the runtime would use, returning
    /// a short non-secret descriptor for the credential check detail. Errors are
    /// surfaced to fail the `auth_credential_loaded` checkpoint.
    pub(super) async fn resolve_credential(self) -> anyhow::Result<String> {
        use anyhow::Context as _;
        match self {
            Self::OpenAi => {
                let credentials = jcode_base::auth::codex::load_credentials()
                    .context("load OpenAI credentials (run `jcode login --provider openai`)")?;
                if credentials.access_token.trim().is_empty() {
                    anyhow::bail!("resolved an empty OpenAI access token");
                }
                Ok("OpenAI credential resolved".to_string())
            }
            Self::Gemini => {
                let tokens = jcode_base::auth::gemini::load_or_refresh_tokens()
                    .await
                    .context("load Gemini OAuth tokens")?;
                if tokens.access_token.trim().is_empty() {
                    anyhow::bail!("resolved an empty Gemini access token");
                }
                Ok("Gemini Code Assist OAuth credential resolved".to_string())
            }
            Self::Cursor => {
                let key = jcode_base::auth::cursor::load_api_key()
                    .context("load Cursor credential (run `jcode login --provider cursor`)")?;
                if key.trim().is_empty() {
                    anyhow::bail!("resolved an empty Cursor credential");
                }
                Ok("Cursor credential resolved".to_string())
            }
            Self::Copilot => {
                let token = jcode_base::auth::copilot::load_github_token()
                    .context("load GitHub Copilot token (run `jcode login --provider copilot`)")?;
                if token.trim().is_empty() {
                    anyhow::bail!("resolved an empty GitHub Copilot token");
                }
                Ok("GitHub Copilot token resolved".to_string())
            }
            Self::Bedrock => {
                if !jcode_base::provider::bedrock::BedrockProvider::has_credentials() {
                    anyhow::bail!(
                        "no AWS Bedrock credentials found (set AWS_BEARER_TOKEN_BEDROCK, AWS_PROFILE, \
                         or AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY)"
                    );
                }
                Ok("AWS Bedrock credential resolved".to_string())
            }
            Self::Jcode => {
                if !jcode_base::subscription_catalog::has_credentials() {
                    anyhow::bail!(
                        "no Jcode subscription credential found (set JCODE_API_KEY or run \
                         `jcode login --provider jcode`)"
                    );
                }
                Ok("Jcode subscription credential resolved".to_string())
            }
            Self::Azure => {
                if !jcode_base::auth::azure::has_configuration() {
                    anyhow::bail!(
                        "Azure OpenAI is not fully configured (need AZURE_OPENAI_ENDPOINT plus an \
                         API key or Entra ID); run `jcode login --provider azure`"
                    );
                }
                Ok(format!(
                    "Azure OpenAI configured ({})",
                    jcode_base::auth::azure::method_detail()
                ))
            }
        }
    }

    /// Pick the cheapest sensible model from a catalog for a smoke run, by
    /// provider-specific heuristics. Returns `None` to let the caller fall back
    /// to the runtime default.
    pub(super) fn cheapest_model(self, catalog: &[String]) -> Option<String> {
        let usable = |m: &&String| {
            let t = m.trim();
            !t.is_empty() && t != "default" && !t.contains("[1m]")
        };
        // Prefer cheaper "mini"/"flash"/"haiku"/"fast" tiers when present.
        let cheap_markers: &[&str] = match self {
            Self::OpenAi => &["mini", "nano"],
            Self::Gemini => &["flash"],
            Self::Cursor => &["composer", "fast", "mini"],
            Self::Copilot => &["mini", "haiku", "flash", "fast"],
            Self::Bedrock => &["haiku", "micro", "lite", "mini", "flash"],
            Self::Jcode => &["mini", "flash", "haiku", "lite", "nano"],
            Self::Azure => &["mini", "nano", "flash", "haiku"],
        };
        for marker in cheap_markers {
            if let Some(model) = catalog
                .iter()
                .filter(usable)
                .find(|m| m.to_ascii_lowercase().contains(marker))
            {
                return Some(model.clone());
            }
        }
        catalog.iter().find(usable).cloned()
    }
}

/// Declarative description of a generic native provider's doctor wiring.
pub(super) struct NativeProviderSpec {
    /// Canonical, normalized provider id (also the ledger/report id).
    pub(super) provider_id: &'static str,
    /// Human display label for messages and the report.
    pub(super) label: &'static str,
    /// jcode-side routing/activation contract for the wiring checkpoints.
    pub(super) contract: WiringContract,
    /// Non-secret description of the credential source for the ledger.
    pub(super) auth_source: &'static str,
    /// Env var to associate with the credential (for `non_secret`), if any.
    pub(super) auth_env_key: Option<&'static str>,
    /// `jcode login` hint surfaced when the credential cannot be resolved.
    pub(super) login_hint: &'static str,
}
