// Purpose: Choose an approved credential and retain the evidence needed to refresh that exact source.
// Invariants: Prefer fresh credentials, keep staged native validation separate from import and never fall back from a missing pin.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: jcode_provider_core [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_tests/external.rs
// ├── crates/jcode-base/src/auth/claude_validation_refresh_tests.rs
// └── crates/jcode-base/src/external_auth/validation.rs
use super::*;

/// Load credentials for the active Anthropic account.
/// Falls through Claude Code -> jcode accounts -> OpenCode, preferring non-expired tokens.
pub fn load_credentials() -> Result<ClaudeCredentials> {
    load_credentials_with_source().map(|(credentials, _)| credentials)
}

/// Capture the approved source together with the credential it supplied.
pub fn load_credentials_with_source() -> Result<(ClaudeCredentials, ClaudeRefreshSource)> {
    load_with_source(true)
}

pub fn load_default_credentials_with_source() -> Result<(ClaudeCredentials, ClaudeRefreshSource)> {
    load_with_source(false)
}

fn load_with_source(
    use_runtime_override: bool,
) -> Result<(ClaudeCredentials, ClaudeRefreshSource)> {
    let (credentials, source) = load_credentials_with_candidate(None, use_runtime_override)?;
    let key = crate::usage::anthropic_usage_cache_key(&credentials.access_token, None);
    crate::usage::observe_selected_key(Some(&key));
    Ok((
        credentials,
        source.context("Credential source is unavailable")?,
    ))
}

/// Validate source precedence without importing or trusting a native snapshot.
pub fn load_credentials_with_staged_native(
    credentials: &ClaudeCredentials,
) -> Result<ClaudeCredentials> {
    load_credentials_with_candidate(Some(credentials), true).map(|(credentials, _)| credentials)
}

fn load_credentials_with_candidate(
    staged_native: Option<&ClaudeCredentials>,
    use_runtime_override: bool,
) -> Result<(ClaudeCredentials, Option<ClaudeRefreshSource>)> {
    let with_source = |(credentials, source)| (credentials, Some(source));
    let now_ms = chrono::Utc::now().timestamp_millis();

    let mut expired_candidates: Vec<(&str, (ClaudeCredentials, Option<ClaudeRefreshSource>))> =
        Vec::new();

    let claude_code_allowed = match claude_code_path() {
        Ok(path) => crate::config::Config::external_auth_source_allowed_for_path_cached(
            CLAUDE_CODE_AUTH_SOURCE_ID,
            &path,
        ),
        Err(error) => {
            crate::logging::debug(&format!(
                "Cannot resolve Claude Code credential path: {error}"
            ));
            false
        }
    };
    if claude_code_allowed && let Ok(creds) = load_claude_code_credentials() {
        let resolved = external_refresh::resolve(
            external_refresh::Source::Claude(ExternalClaudeAuthSource::ClaudeCode),
            creds,
        )
        .map(with_source)?;
        if resolved.0.expires_at > now_ms {
            return Ok(resolved);
        }
        expired_candidates.push(("claude", resolved));
    }

    // Claude Code's `CLAUDE_CODE_OAUTH_TOKEN` env var. Reading the env var is
    // cheap and never prompts, so it is consulted live on the hot path (after
    // the user has approved importing Claude Code native credentials). The
    // macOS Keychain is NOT read here: it can trigger an interactive unlock
    // prompt, so it is read once at import time and copied into jcode's own
    // auth.json (see `import_native_credentials_into_account`).
    if (staged_native.is_some() || native_source_allowed())
        && let Some(creds) = load_claude_code_env_credentials()
    {
        let resolved = if staged_native.is_some() {
            (creds, None)
        } else {
            with_source(external_refresh::resolve(
                external_refresh::Source::Native,
                creds,
            )?)
        };
        if resolved.0.expires_at > now_ms {
            return Ok(resolved);
        }
        expired_candidates.push(("claude-native", resolved));
    }

    let jcode_credentials = match staged_native {
        Some(credentials) => Ok((credentials.clone(), None)),
        None => load_jcode_credentials(use_runtime_override).map(with_source),
    };
    if let Ok(resolved) = jcode_credentials {
        if resolved.0.expires_at > now_ms {
            return Ok(resolved);
        }
        expired_candidates.push(("jcode", resolved));
    }

    let opencode_allowed = match opencode_path() {
        Ok(path) => {
            crate::config::Config::external_auth_source_allowed_for_path_cached(
                OPENCODE_AUTH_SOURCE_ID,
                &path,
            ) || crate::config::Config::external_auth_source_allowed_for_path_cached(
                crate::auth::external::OPENCODE_AUTH_JSON_SOURCE_ID,
                &path,
            )
        }
        Err(error) => {
            crate::logging::debug(&format!("Cannot resolve OpenCode credential path: {error}"));
            false
        }
    };
    if opencode_allowed && let Ok(creds) = load_opencode_credentials() {
        let resolved = external_refresh::resolve(
            external_refresh::Source::Claude(ExternalClaudeAuthSource::OpenCode),
            creds,
        )
        .map(with_source)?;
        if resolved.0.expires_at > now_ms {
            return Ok(resolved);
        }
        expired_candidates.push(("opencode", resolved));
    }

    if let Some(resolved) =
        crate::auth::external::load_anthropic_oauth_tokens_with_source(|tokens, source| {
            let creds = ClaudeCredentials {
                access_token: tokens.access_token,
                refresh_token: tokens.refresh_token,
                expires_at: tokens.expires_at,
                scopes: Vec::new(),
                subscription_type: Some("max".to_string()),
            };
            let resolved = with_source(external_refresh::resolve(
                external_refresh::Source::Other(source),
                creds,
            )?);
            let expires_at = resolved.0.expires_at;
            Ok((resolved, expires_at))
        })?
    {
        if resolved.0.expires_at > now_ms {
            return Ok(resolved);
        }
        expired_candidates.push(("external", resolved));
    }

    if let Some((_source, creds)) = expired_candidates.into_iter().next() {
        return Ok(creds);
    }

    anyhow::bail!("No Claude OAuth credentials found (checked Claude Code, jcode, external auth)")
}

/// Load credentials from the active jcode account (multi-account aware).
fn load_jcode_credentials(
    use_runtime_override: bool,
) -> Result<(ClaudeCredentials, ClaudeRefreshSource)> {
    let _lock = crate::auth::account_store::lock_home_store("auth.json")?;
    let auth = load_auth_file()?;
    if auth.anthropic_accounts.is_empty() {
        anyhow::bail!("No anthropic accounts configured in jcode auth.json");
    }

    let active_label = use_runtime_override
        .then(get_active_account_override)
        .flatten()
        .or(auth.active_anthropic_account.clone())
        .unwrap_or_else(primary_account_label);

    let account = auth
        .anthropic_accounts
        .iter()
        .find(|a| a.label == active_label)
        .or_else(|| auth.anthropic_accounts.first())
        .context("No anthropic accounts in jcode auth.json")?;

    Ok((
        ClaudeCredentials {
            access_token: account.access.clone(),
            refresh_token: account.refresh.clone(),
            expires_at: account.expires,
            scopes: account.scopes.clone(),
            subscription_type: account
                .subscription_type
                .clone()
                .or_else(|| Some("max".to_string())),
        },
        saved_grants::captured_account_source(&auth, account)?,
    ))
}

// ---- Credential loading (used by provider) ----

/// Check if OAuth credentials are available (quick check, doesn't validate)
pub fn has_credentials() -> bool {
    load_credentials().is_ok()
}

/// Get the subscription type (e.g., "pro", "max") if available.
pub fn get_subscription_type() -> Option<String> {
    load_credentials().ok().and_then(|c| c.subscription_type)
}

/// Check if the subscription is Claude Max (allows Opus models).
/// Returns true if subscription type is "max" or unknown (benefit of the doubt).
pub fn is_max_subscription() -> bool {
    match get_subscription_type() {
        Some(t) => t != "pro",
        None => true,
    }
}

fn credentials_from_account(account: &AnthropicAccount) -> ClaudeCredentials {
    ClaudeCredentials {
        access_token: account.access.clone(),
        refresh_token: account.refresh.clone(),
        expires_at: account.expires,
        scopes: account.scopes.clone(),
        subscription_type: account
            .subscription_type
            .clone()
            .or_else(|| Some("max".to_string())),
    }
}

/// Load credentials for `scope`, returning the jcode account label they came
/// from (`None` when an external source such as Claude Code served them).
///
/// `Default` behaves exactly like [`load_credentials`]. `Pinned` reads only
/// the jcode-stored account the pin resolves to, never an external source,
/// and fails with [`crate::auth::account_store::PinnedAccountMissing`] when
/// that account is gone.
pub fn load_credentials_scoped(
    scope: crate::auth::AccountScope<'_>,
) -> Result<(ClaudeCredentials, Option<String>)> {
    match scope {
        crate::auth::AccountScope::Default => {
            let creds = load_credentials()?;
            let label = load_auth_file().ok().and_then(|auth| {
                auth.anthropic_accounts
                    .iter()
                    .find(|account| {
                        account.refresh == creds.refresh_token
                            && account.access == creds.access_token
                    })
                    .map(|account| account.label.clone())
            });
            Ok((creds, label))
        }
        crate::auth::AccountScope::Pinned(pin) => {
            let auth = load_auth_file()?;
            let label = resolve_pin_in(pin, &auth).ok_or_else(|| {
                anyhow::Error::new(crate::auth::account_store::PinnedAccountMissing(
                    pin.label.clone(),
                ))
            })?;
            let account = auth
                .anthropic_accounts
                .iter()
                .find(|account| account.label == label)
                .context("pinned Claude account disappeared")?;
            Ok((credentials_from_account(account), Some(label)))
        }
    }
}
