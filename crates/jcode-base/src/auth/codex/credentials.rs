// Purpose: Resolve saved, legacy, external and API key credentials for default and pinned callers.
// Invariants: Require approval for legacy files and fail a missing pin without trying another login.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: jcode_provider_env [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex_tests.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
use super::*;

pub fn load_credentials() -> Result<CodexCredentials> {
    if let Ok(creds) = load_oauth_credentials_internal(false) {
        return Ok(creds);
    }

    if let Ok(creds) = load_api_key_credentials() {
        return Ok(creds);
    }

    if let Ok(creds) = load_oauth_credentials_internal(true) {
        return Ok(creds);
    }

    anyhow::bail!("No OpenAI tokens or API key found")
}

pub fn load_oauth_credentials() -> Result<CodexCredentials> {
    load_oauth_credentials_internal(true)
}

/// Load OAuth credentials for `scope`, returning the jcode account label they
/// came from (`None` when a legacy/external source served them).
///
/// `Default` behaves exactly like [`load_oauth_credentials`]. `Pinned` reads
/// only the jcode-stored account the pin resolves to and fails with
/// [`crate::auth::account_store::PinnedAccountMissing`] when it is gone.
pub fn load_oauth_credentials_scoped(
    scope: crate::auth::AccountScope<'_>,
) -> Result<(CodexCredentials, Option<String>)> {
    match scope {
        crate::auth::AccountScope::Default => {
            let creds = load_oauth_credentials()?;
            let label = load_auth_file().ok().and_then(|auth| {
                auth.openai_accounts
                    .iter()
                    .find(|account| {
                        account.refresh_token == creds.refresh_token
                            && account.access_token == creds.access_token
                    })
                    .map(|account| account.label.clone())
            });
            Ok((creds, label))
        }
        crate::auth::AccountScope::Pinned(pin) => {
            let auth = load_auth_file()?;
            let label = resolve_pin_in(pin, &auth).ok_or_else(|| {
                if pin.identity.as_deref().is_some_and(|id| id.contains('@') && !id.starts_with("id:") && !id.starts_with("rt:")) {
                    return anyhow::anyhow!("OpenAI email-only account pin is missing or ambiguous; select the workspace account again");
                }
                anyhow::Error::new(crate::auth::account_store::PinnedAccountMissing(
                    pin.label.clone(),
                ))
            })?;
            let account = auth
                .openai_accounts
                .iter()
                .find(|account| account.label == label)
                .context("pinned OpenAI account disappeared")?;
            Ok((credentials_from_account(account), Some(label)))
        }
    }
}

fn resolve_pin_in(pin: &crate::auth::AccountPin, auth: &JcodeOpenAiAuthFile) -> Option<String> {
    // Older sessions stored email-only pins. Migrate only when the email names
    // exactly one saved account, never use the positional label to guess a
    // workspace when multiple subscriptions share that email.
    if pin.record_id.is_none()
        && let Some(identity) = pin.identity.as_deref()
        && identity.contains('@')
        && !identity.starts_with("id:")
        && !identity.starts_with("rt:")
    {
        let mut matches = auth.openai_accounts.iter().filter(|account| {
            account
                .email
                .clone()
                .or_else(|| account.id_token.as_deref().and_then(extract_email))
                .is_some_and(|email| email.trim().eq_ignore_ascii_case(identity))
        });
        let account = matches.next()?;
        return matches.next().is_none().then(|| account.label.clone());
    }
    crate::auth::account_store::resolve_pin(
        pin,
        &auth.openai_accounts,
        |account| account.label.as_str(),
        account_identity,
        |account| account.record_id.as_deref(),
    )
}

/// Current label of the stored account a pin names (identity first, then label).
pub fn resolve_pin(pin: &crate::auth::AccountPin) -> Option<String> {
    let auth = load_auth_file().ok()?;
    resolve_pin_in(pin, &auth)
}

/// Stored default account (persisted active, else first). Unlike
/// [`active_account_label`] this ignores the one-shot runtime override.
pub fn default_account_label() -> Option<String> {
    let auth = load_auth_file().ok()?;
    crate::auth::account_store::default_account_label(
        auth.active_openai_account.as_deref(),
        &auth.openai_accounts,
        |account| account.label.as_str(),
    )
}

/// Build a pin (label plus identity) for the stored account at `label`.
pub fn pin_for_label(label: &str) -> Result<crate::auth::AccountPin> {
    let auth = load_auth_file()?;
    crate::auth::account_store::pin_for_label(
        label,
        &auth.openai_accounts,
        |account| account.label.as_str(),
        account_identity,
        |account| account.record_id.as_deref(),
        "No OpenAI account with label '{}' found",
    )
}

fn load_oauth_credentials_internal(return_expired: bool) -> Result<CodexCredentials> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut expired_candidates: Vec<(&str, CodexCredentials)> = Vec::new();
    let legacy_allowed = legacy_auth_allowed();

    if let Ok(creds) = load_jcode_credentials() {
        if creds
            .expires_at
            .map(|expires_at| expires_at > now_ms)
            .unwrap_or(true)
        {
            return Ok(creds);
        }
        expired_candidates.push(("jcode", creds));
    }

    if legacy_allowed && let Ok(creds) = load_legacy_oauth_credentials() {
        if creds
            .expires_at
            .map(|expires_at| expires_at > now_ms)
            .unwrap_or(true)
        {
            return Ok(creds);
        }
        expired_candidates.push(("legacy", creds));
    }

    if let Some(tokens) = crate::auth::external::load_openai_oauth_tokens() {
        let creds = CodexCredentials {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            id_token: None,
            account_id: None,
            expires_at: Some(tokens.expires_at),
        };
        if creds
            .expires_at
            .map(|expires_at| expires_at > now_ms)
            .unwrap_or(true)
        {
            return Ok(creds);
        }
        expired_candidates.push(("external", creds));
    }

    if return_expired && let Some((_source, creds)) = expired_candidates.into_iter().next() {
        return Ok(creds);
    }

    anyhow::bail!("No OpenAI OAuth tokens found")
}

pub fn load_api_key_credentials() -> Result<CodexCredentials> {
    if let Some(api_key) = load_env_api_key() {
        return Ok(CodexCredentials {
            access_token: api_key,
            refresh_token: String::new(),
            id_token: None,
            account_id: None,
            expires_at: None,
        });
    }

    if legacy_auth_allowed()
        && let Ok(creds) = load_legacy_api_key_credentials()
    {
        return Ok(creds);
    }

    anyhow::bail!("No OpenAI API key found")
}

pub fn load_credentials_for_account(label: &str) -> Result<CodexCredentials> {
    let auth = load_auth_file()?;
    let account = auth
        .openai_accounts
        .iter()
        .find(|account| account.label == label)
        .with_context(|| format!("No OpenAI account with label '{}'", label))?;
    Ok(credentials_from_account(account))
}

fn load_jcode_credentials() -> Result<CodexCredentials> {
    let auth = load_auth_file()?;
    if auth.openai_accounts.is_empty() {
        anyhow::bail!("No OpenAI accounts configured in jcode auth file")
    }

    let active_label = get_active_account_override()
        .or(auth.active_openai_account)
        .unwrap_or_else(primary_account_label);

    let account = auth
        .openai_accounts
        .iter()
        .find(|account| account.label == active_label)
        .or_else(|| auth.openai_accounts.first())
        .context("No OpenAI accounts in jcode auth file")?;

    Ok(credentials_from_account(account))
}

fn load_legacy_oauth_credentials() -> Result<CodexCredentials> {
    let file = load_legacy_auth_file()?;
    let tokens = file
        .tokens
        .context("No OAuth tokens found in legacy Codex auth file")?;
    Ok(credentials_from_legacy_tokens(&tokens))
}

fn load_legacy_api_key_credentials() -> Result<CodexCredentials> {
    let file = load_legacy_auth_file()?;
    let api_key = file
        .api_key
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .context("No API key found in legacy Codex auth file")?;
    Ok(CodexCredentials {
        access_token: api_key,
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    })
}

fn load_legacy_auth_file() -> Result<LegacyAuthFile> {
    let path = crate::storage::validate_external_auth_file(&legacy_auth_path()?)?;
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Could not read credentials from {:?}", path))?;
    serde_json::from_str(&content).context("Could not parse Codex credentials")
}

fn load_env_api_key() -> Option<String> {
    jcode_env::var("OPENAI_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            crate::provider_catalog::load_api_key_from_env_or_config("OPENAI_API_KEY", "openai.env")
        })
}
