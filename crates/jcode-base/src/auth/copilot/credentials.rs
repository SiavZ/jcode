// Purpose: Resolve the configured host's token, manage external approval and decide when failed validation blocks automatic use.
// Invariants: Respect source consent, give explicit environment overrides precedence and gate gh fallback on opt-in.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: jcode_env [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/files.rs
// ├── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// └── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
use super::*;

/// Load a GitHub OAuth token from standard Copilot/CLI config locations.
///
/// Checks in order:
/// 1. COPILOT_GITHUB_TOKEN environment variable
/// 2. GH_TOKEN environment variable
/// 3. GITHUB_TOKEN environment variable
/// 4. Jcode-saved grants for the selected host
/// 5. ~/.copilot/config.json (official Copilot CLI plaintext fallback)
/// 6. ~/.config/github-copilot/hosts.json (legacy Copilot CLI)
/// 7. ~/.config/github-copilot/apps.json (legacy VS Code)
/// 8. trusted OpenCode/pi auth.json OAuth entries
/// 9. optional `gh auth token` fallback when JCODE_COPILOT_ALLOW_GH_AUTH_TOKEN=1
pub fn load_github_token() -> Result<String> {
    load_github_token_with_endpoints(&CopilotEndpoints::load()?)
}

pub fn load_github_token_with_endpoints(endpoints: &CopilotEndpoints) -> Result<String> {
    load_github_token_inner(endpoints, true)
}

fn load_github_token_inner(
    endpoints: &CopilotEndpoints,
    should_allow_gh_cli: bool,
) -> Result<String> {
    // Env vars first: cheap to read and they must win immediately when the
    // user changes them, so they are never served from (or shadowed by) the
    // file-source cache below.
    for env_key in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(token) = jcode_env::var(env_key)
            && !token.trim().is_empty()
        {
            return Ok(token.trim().to_string());
        }
    }

    let scope = CredentialCacheScope::load()?;
    if let Some(token) = cached_github_token(&endpoints.host, &scope) {
        return Ok(token);
    }

    let hosts_path = ExternalCopilotAuthSource::HostsJson.path();
    // An explicit Jcode login wins over older, separately approved imports.
    if scope.permits(COPILOT_HOSTS_AUTH_SOURCE_ID, &hosts_path)
        && let Ok(token) = load_token_from_json_for_host(&hosts_path, &endpoints.host, true)
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    let config_path = ExternalCopilotAuthSource::ConfigJson.path();
    if scope.permits(COPILOT_CONFIG_JSON_SOURCE_ID, &config_path)
        && let Ok(token) = load_token_from_config_json_with_host(&config_path, endpoints)
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    if scope.permits(COPILOT_HOSTS_AUTH_SOURCE_ID, &hosts_path)
        && let Ok(token) = load_token_from_json_with_host(&hosts_path, &endpoints.host)
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    let apps_path = ExternalCopilotAuthSource::AppsJson.path();
    if scope.permits(COPILOT_APPS_AUTH_SOURCE_ID, &apps_path)
        && let Ok(token) = load_token_from_json_with_host(&apps_path, &endpoints.host)
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    if !endpoints.is_enterprise()
        && let Some(token) = crate::auth::external::load_copilot_oauth_token()
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    if should_allow_gh_cli
        && allow_gh_cli_fallback()
        && let Some(token) = load_token_from_gh_cli(&endpoints.host)
    {
        cache_github_token(&endpoints.host, &scope, &token);
        return Ok(token);
    }

    anyhow::bail!(
        "GitHub Copilot token not found. \
         Set COPILOT_GITHUB_TOKEN/GH_TOKEN/GITHUB_TOKEN, run `jcode login --provider copilot`, \
         or set JCODE_COPILOT_ALLOW_GH_AUTH_TOKEN=1 to explicitly reuse `gh auth token`."
    )
}

fn copilot_env_token_present() -> bool {
    ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"]
        .into_iter()
        .any(|env_key| {
            jcode_env::var(env_key)
                .ok()
                .map(|token| !token.trim().is_empty())
                .unwrap_or(false)
        })
}

/// Return true when a recent `auth-test` proved the discovered Copilot token is
/// not exchangeable for a Copilot API token.
///
/// Copilot is unusual because a local GitHub OAuth token can exist while the
/// account is not entitled to Copilot, or the token is otherwise rejected by the
/// Copilot token service. Presence-only checks are still useful for explicit
/// diagnostics, but they must not cause startup/default-provider selection to
/// silently choose Copilot as a usable provider after a known token-exchange
/// failure. Environment tokens are treated as an explicit override because they
/// may be a newly supplied credential that is not represented by the saved
/// validation record.
pub fn validation_failure_blocks_auto_use() -> bool {
    if copilot_env_token_present() {
        return false;
    }

    let Some(record) = crate::auth::validation::get("copilot") else {
        return false;
    };
    if record.success {
        return false;
    }

    let age_ms = chrono::Utc::now()
        .timestamp_millis()
        .saturating_sub(record.checked_at_ms);
    if age_ms > FAILED_VALIDATION_AUTO_USE_TTL_MS {
        return false;
    }

    let summary = record.summary.to_ascii_lowercase();
    summary.contains("copilot token exchange failed")
        && (summary.contains("http 401")
            || summary.contains("http 403")
            || summary.contains("feature_flag_blocked")
            || summary.contains("resource not accessible"))
}

/// Check if Copilot credentials are available (without loading the full token)
pub fn has_copilot_credentials() -> bool {
    load_github_token().is_ok()
}

/// Fast local Copilot credential probe for startup-sensitive paths.
///
/// This intentionally avoids the `gh auth token` fallback because spawning the
/// GitHub CLI is too expensive for the fast auth snapshot.
pub fn has_copilot_credentials_fast() -> bool {
    CopilotEndpoints::load()
        .and_then(|endpoints| load_github_token_inner(&endpoints, false))
        .is_ok()
}

pub fn preferred_external_auth_source() -> Option<ExternalCopilotAuthSource> {
    let Ok(endpoints) = CopilotEndpoints::load() else {
        return None;
    };
    // OpenCode and Pi only hold public github.com grants.
    let enterprise = endpoints.is_enterprise();
    [
        ExternalCopilotAuthSource::ConfigJson,
        ExternalCopilotAuthSource::HostsJson,
        ExternalCopilotAuthSource::AppsJson,
        ExternalCopilotAuthSource::OpenCodeAuth,
        ExternalCopilotAuthSource::PiAuth,
    ]
    .into_iter()
    .filter(|source| {
        !enterprise
            || !matches!(
                source,
                ExternalCopilotAuthSource::OpenCodeAuth | ExternalCopilotAuthSource::PiAuth
            )
    })
    .find(|source| match source {
        ExternalCopilotAuthSource::OpenCodeAuth => {
            let path = source.path();
            path.exists()
                && !crate::auth::external::source_allowed(
                    crate::auth::external::ExternalAuthSource::OpenCode,
                )
                && crate::auth::external::source_has_copilot_oauth(
                    crate::auth::external::ExternalAuthSource::OpenCode,
                )
        }
        ExternalCopilotAuthSource::PiAuth => {
            let path = source.path();
            path.exists()
                && !crate::auth::external::source_allowed(
                    crate::auth::external::ExternalAuthSource::Pi,
                )
                && crate::auth::external::source_has_copilot_oauth(
                    crate::auth::external::ExternalAuthSource::Pi,
                )
        }
        _ => source.path().exists(),
    })
}

pub fn has_unconsented_external_auth() -> Option<ExternalCopilotAuthSource> {
    let source = preferred_external_auth_source()?;
    let allowed = match source {
        ExternalCopilotAuthSource::OpenCodeAuth => crate::auth::external::source_allowed(
            crate::auth::external::ExternalAuthSource::OpenCode,
        ),
        ExternalCopilotAuthSource::PiAuth => {
            crate::auth::external::source_allowed(crate::auth::external::ExternalAuthSource::Pi)
        }
        _ => crate::config::Config::external_auth_source_allowed_for_path(
            source.source_id(),
            &source.path(),
        ),
    };
    if allowed { None } else { Some(source) }
}

pub fn trust_external_auth_source(source: ExternalCopilotAuthSource) -> Result<()> {
    match source {
        ExternalCopilotAuthSource::OpenCodeAuth => {
            crate::auth::external::trust_external_auth_source(
                crate::auth::external::ExternalAuthSource::OpenCode,
            )?;
        }
        ExternalCopilotAuthSource::PiAuth => {
            crate::auth::external::trust_external_auth_source(
                crate::auth::external::ExternalAuthSource::Pi,
            )?;
        }
        _ => {
            crate::config::Config::allow_external_auth_source_for_path(
                source.source_id(),
                &source.path(),
            )?;
        }
    }
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

/// Save a token for the configured host, preserving credentials for other hosts.
pub fn save_github_token(token: &str, username: &str) -> Result<()> {
    CopilotLogin::begin(None)?.finish(token, username)
}
