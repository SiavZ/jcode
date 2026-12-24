// Purpose: Select API key or OAuth mode, import approved CLI credentials and maintain the Gemini token cache.
// Invariants: Respect the OAuth override, keep imported files unchanged and record refresh outcomes for the original grant.
// Outbound module/file tree:
// crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini/cli.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/gemini_tests.rs
// ├── crates/jcode-base/src/auth/google_oauth.rs
// ├── crates/jcode-base/src/auth/refresh_coordinator.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: jcode_provider_env [runtime]
// ├── external: reqwest [test]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-base/src/account_login/local_identity.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/auth/gemini_tests.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/config_tests_additional_tests.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── src/cli/login/gemini.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// ├── src/cli/login/scriptable/start.rs
// ├── src/cli/login/tests/pending_login.rs
// └── src/cli/provider_init/oauth_consent.rs
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const GOOGLE_AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
pub const GEMINI_MANUAL_REDIRECT_URI: &str = "https://codeassist.google.com/authcode";
pub const GEMINI_CLI_AUTH_SOURCE_ID: &str = "gemini_cli_oauth_creds";
// OAuth credentials from Google's official Gemini CLI (@google/gemini-cli).
// These are for a "Desktop app" OAuth type where the client secret is safe to embed.
// See: https://developers.google.com/identity/protocols/oauth2#installed
// gitleaks:allow - public desktop OAuth credentials, safe to embed
const GEMINI_CLIENT_ID: &str =
    "681255809395-oo8ft2oprdrnp9e3aqf6av3hmdib135j.apps.googleusercontent.com"; // gitleaks:allow
const GEMINI_CLIENT_SECRET: &str = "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"; // gitleaks:allow
// Env vars can override the hardcoded credentials if needed
const GEMINI_CLIENT_ID_ENV: &str = "GEMINI_CLIENT_ID";
const GEMINI_CLIENT_SECRET_ENV: &str = "GEMINI_CLIENT_SECRET";
const GEMINI_SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/cloud-platform",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
];

/// Environment variable names that hold an official Gemini Developer API key
/// (Google AI Studio). Checked in order; the first non-empty value wins.
pub const GEMINI_API_KEY_ENV_VARS: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY"];
/// Config file that may persist a saved Gemini Developer API key.
pub const GEMINI_API_KEY_ENV_FILE: &str = "gemini.env";

/// Resolve an official Gemini Developer API key from the environment or the
/// saved `gemini.env` config file.
///
/// Unlike the OAuth Code Assist path (which talks to cloudcode-pa with a free
/// quota tier), an API key authenticates directly against
/// `generativelanguage.googleapis.com` and uses the key's own quota. Preferring
/// the env var keeps it consistent with every other API-key provider in jcode.
pub fn api_key() -> Option<String> {
    for env_key in GEMINI_API_KEY_ENV_VARS {
        if let Some(key) = crate::provider_catalog::load_api_key_from_env_or_config(
            env_key,
            GEMINI_API_KEY_ENV_FILE,
        ) {
            return Some(key);
        }
    }
    None
}

/// True when an official Gemini Developer API key is configured.
pub fn has_api_key() -> bool {
    api_key().is_some()
}

/// True when the `gemini` provider must stay on Code Assist OAuth even though
/// an API key exists (`JCODE_GEMINI_FORCE_OAUTH`, or `[provider]
/// gemini_force_oauth = true`). Explicit environment overrides are applied by
/// the reloadable config loader. `gemini-api` always uses the key.
pub fn force_oauth() -> bool {
    crate::config::config().provider.gemini_force_oauth
}

/// Configured Code Assist project, with explicit environment precedence.
pub fn cloud_project() -> Option<String> {
    crate::config::config()
        .provider
        .gemini_project
        .as_deref()
        .map(str::trim)
        .filter(|project| !project.is_empty())
        .map(str::to_owned)
}

/// True when the `gemini` provider will actually send with an API key: a key
/// is present and OAuth is not pinned. Use this, not `has_api_key`, when the
/// question is "which route will `gemini` take".
pub fn uses_api_key() -> bool {
    !force_oauth() && has_api_key()
}

pub fn resolved_credential() -> jcode_provider_core::ResolvedCredential {
    if uses_api_key() {
        jcode_provider_core::ResolvedCredential::ApiKey
    } else {
        jcode_provider_core::ResolvedCredential::Oauth
    }
}

/// Persist a Gemini Developer API key to the `gemini.env` config file under the
/// canonical `GEMINI_API_KEY` name.
pub fn save_api_key(key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        anyhow::bail!("Gemini API key cannot be empty");
    }
    crate::provider_catalog::save_named_api_key(
        GEMINI_API_KEY_ENV_FILE,
        GEMINI_API_KEY_ENV_VARS[0],
        key,
    )?;
    super::AuthStatus::invalidate_cache();
    Ok(())
}

fn gemini_client_id() -> String {
    jcode_env::var(GEMINI_CLIENT_ID_ENV).unwrap_or_else(|_| GEMINI_CLIENT_ID.to_string())
}

fn gemini_client_secret() -> String {
    jcode_env::var(GEMINI_CLIENT_SECRET_ENV).unwrap_or_else(|_| GEMINI_CLIENT_SECRET.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

impl GeminiTokens {
    pub fn is_expired(&self) -> bool {
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.expires_at <= now_ms + 60_000
    }

    /// Import labels can become the onboarding default. Match AuthStatus without
    /// refreshing the source: a rejected refresh token matters only at renewal.
    pub(crate) fn validate_for_import(&self) -> Result<()> {
        if self.access_token.trim().is_empty() && self.refresh_token.trim().is_empty() {
            anyhow::bail!("Gemini source did not expose a usable access or refresh token.");
        }
        if self.is_expired() {
            super::refresh_state::ensure_refresh_allowed(
                "gemini",
                &self.refresh_token,
                "Sign in again before importing Gemini credentials.",
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
struct GoogleTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    expires_in: i64,
}

#[derive(Debug, Deserialize)]
struct GoogleUserInfo {
    #[serde(rename = "id")]
    _id: Option<String>,
    email: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiCliOAuthCredentials {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expiry_date: Option<i64>,
    expires_at: Option<i64>,
    expires_in: Option<i64>,
}

/// Check if native Gemini OAuth tokens are available (including imported Gemini CLI tokens).
pub fn has_cached_auth() -> bool {
    load_tokens().is_ok()
}

pub fn tokens_path() -> Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("gemini_oauth.json"))
}

pub fn gemini_cli_oauth_path() -> Result<std::path::PathBuf> {
    crate::storage::user_home_path(".gemini/oauth_creds.json")
}

pub fn gemini_cli_auth_source_exists() -> bool {
    gemini_cli_oauth_path()
        .map(|path| path.exists())
        .unwrap_or(false)
}

pub fn has_unconsented_cli_auth() -> bool {
    gemini_cli_oauth_path()
        .ok()
        .filter(|path| path.exists())
        .map(|path| {
            !crate::config::Config::external_auth_source_allowed_for_path(
                GEMINI_CLI_AUTH_SOURCE_ID,
                &path,
            )
        })
        .unwrap_or(false)
}

pub fn trust_cli_auth_for_future_use() -> Result<()> {
    crate::config::Config::allow_external_auth_source_for_path(
        GEMINI_CLI_AUTH_SOURCE_ID,
        &gemini_cli_oauth_path()?,
    )?;
    super::AuthStatus::invalidate_cache();
    Ok(())
}

pub fn load_tokens() -> Result<GeminiTokens> {
    let native_path = tokens_path()?;
    if native_path.exists() {
        crate::storage::harden_secret_file_permissions(&native_path);
        return crate::storage::read_json(&native_path)
            .with_context(|| format!("Failed to read {}", native_path.display()));
    }

    let cli_path = gemini_cli_oauth_path()?;
    if cli_path.exists()
        && crate::config::Config::external_auth_source_allowed_for_path(
            GEMINI_CLI_AUTH_SOURCE_ID,
            &cli_path,
        )
    {
        let safe_path = crate::storage::validate_external_auth_file(&cli_path)?;
        let raw = std::fs::read_to_string(&safe_path)
            .with_context(|| format!("Failed to read {}", cli_path.display()))?;
        let imported: GeminiCliOAuthCredentials = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse {}", cli_path.display()))?;
        let refresh_token = imported
            .refresh_token
            .filter(|value| !value.trim().is_empty());
        let access_token = imported
            .access_token
            .filter(|value| !value.trim().is_empty());
        if let (Some(refresh_token), Some(access_token)) = (refresh_token, access_token) {
            let expires_at = imported
                .expiry_date
                .or(imported.expires_at)
                .or_else(|| {
                    imported.expires_in.map(|expires_in| {
                        chrono::Utc::now().timestamp_millis() + (expires_in * 1000)
                    })
                })
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() - 1);
            return Ok(GeminiTokens {
                access_token,
                refresh_token,
                expires_at,
                email: None,
            });
        }
    }

    if let Some(tokens) = crate::auth::external::load_gemini_oauth_tokens() {
        return Ok(GeminiTokens {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            expires_at: tokens.expires_at,
            email: None,
        });
    }

    anyhow::bail!("No Gemini OAuth tokens found. Run `jcode login --provider gemini`.")
}

pub fn save_tokens(tokens: &GeminiTokens) -> Result<()> {
    let path = tokens_path()?;
    crate::storage::write_json_secret(&path, tokens)?;
    Ok(())
}

pub fn clear_tokens() -> Result<()> {
    let path = tokens_path()?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub async fn load_or_refresh_tokens() -> Result<GeminiTokens> {
    let tokens = load_tokens()?;
    if tokens.is_expired() {
        refresh_tokens(&tokens).await
    } else {
        Ok(tokens)
    }
}

/// Refresh Gemini OAuth tokens, serialized via the refresh coordinator so
/// concurrent callers do not race the token endpoint and the stored file.
pub async fn refresh_tokens(tokens: &GeminiTokens) -> Result<GeminiTokens> {
    crate::auth::refresh_coordinator::single_flight(
        "gemini".to_string(),
        || load_tokens().ok(),
        |stored: &GeminiTokens| !stored.is_expired(),
        {
            let observed = tokens.clone();
            move |stored: Option<GeminiTokens>| async move {
                let source = stored.unwrap_or(observed);
                refresh_tokens_uncoordinated(&source).await
            }
        },
    )
    .await
}

async fn refresh_tokens_uncoordinated(tokens: &GeminiTokens) -> Result<GeminiTokens> {
    let result: Result<GeminiTokens> = async {
        let refreshed = crate::auth::google_oauth::refresh_access_token(
            "Gemini",
            &gemini_client_id(),
            &gemini_client_secret(),
            &tokens.refresh_token,
            None,
        )
        .await?;
        let refreshed = GeminiTokens {
            access_token: refreshed.access_token,
            refresh_token: refreshed.refresh_token,
            expires_at: refreshed.expires_at_ms,
            email: tokens.email.clone(),
        };
        save_tokens(&refreshed)?;
        Ok(refreshed)
    }
    .await;

    // Shared recorder: a permanently rejected refresh token becomes terminal
    // so background sweeps stop retrying it; transient failures stay retryable.
    crate::auth::refresh_state::record_refresh_outcome("gemini", &tokens.refresh_token, &result);

    result
}

/// A fresh Google id token for the stored Gemini login, for proving its email
/// to the Jcode account service. Refreshes (Google does not rotate refresh
/// tokens for this grant, but a rotated one is saved anyway).
pub async fn fresh_id_token() -> Result<(Option<String>, String)> {
    let tokens = load_tokens()?;
    let refreshed = crate::auth::google_oauth::refresh_access_token(
        "Gemini",
        &gemini_client_id(),
        &gemini_client_secret(),
        &tokens.refresh_token,
        None,
    )
    .await?;
    let id_token = refreshed
        .id_token
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Gemini refresh returned no id token"))?;
    save_tokens(&GeminiTokens {
        access_token: refreshed.access_token,
        refresh_token: refreshed.refresh_token,
        expires_at: refreshed.expires_at_ms,
        email: tokens.email.clone(),
    })?;
    Ok((tokens.email, id_token))
}

mod login;
pub use login::*;

mod cli;
pub use cli::*;

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;

#[cfg(test)]
mod authorization_code_request_tests {
    use super::*;

    #[test]
    fn serialized_exchange_survives_source_release() {
        for verifier in [None, Some("verifier +/&=")] {
            let builder = {
                let client = reqwest::Client::new();
                let code = String::from(" \tcode +/&=\n");
                let redirect = String::from("http://localhost/callback?x=1&y=2");
                let verifier = verifier.map(str::to_owned);
                authorization_code_request(
                    &client,
                    "test-client +".to_owned(),
                    "test-secret &=+".to_owned(),
                    &code,
                    verifier.as_deref(),
                    &redirect,
                )
            };
            // Build only after the helper's form and all caller inputs are gone.
            // No request is sent and no credentials or environment are read.
            let request = builder.build().unwrap();
            assert_eq!(request.method(), reqwest::Method::POST);
            assert_eq!(request.url().as_str(), GOOGLE_TOKEN_URL);
            assert_eq!(
                request.headers()[reqwest::header::CONTENT_TYPE],
                "application/x-www-form-urlencoded"
            );
            let mut expected = String::from(
                "grant_type=authorization_code&client_id=test-client+%2B&client_secret=test-secret+%26%3D%2B&code=code+%2B%2F%26%3D&redirect_uri=http%3A%2F%2Flocalhost%2Fcallback%3Fx%3D1%26y%3D2",
            );
            if verifier.is_some() {
                expected.push_str("&code_verifier=verifier+%2B%2F%26%3D");
            }
            assert_eq!(
                request.body().unwrap().as_bytes().unwrap(),
                expected.as_bytes()
            );
        }
    }
}
