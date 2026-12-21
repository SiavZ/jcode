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
    // Expiry does not authorize switching subscription users to a metered
    // API key. Explicit API selections call load_api_key_credentials directly.
    if let Some(creds) = preferred_oauth_credentials()? {
        return Ok(creds);
    }
    load_api_key_credentials().context("No OpenAI tokens or API key found")
}

pub fn load_oauth_credentials() -> Result<CodexCredentials> {
    preferred_oauth_credentials()?.context("No OpenAI OAuth tokens found")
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

fn preferred_oauth_credentials() -> Result<Option<CodexCredentials>> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut expired = None;
    let mut rejected = None;
    type Source = fn() -> Result<Option<CodexCredentials>>;
    let sources: [Source; 3] = [
        load_jcode_credentials,
        load_legacy_oauth_credentials,
        || Ok(crate::auth::external::load_openai_oauth_tokens().map(Into::into)),
    ];
    for load in sources {
        let Some(creds) = load()? else { continue };
        if creds.expires_at.is_none_or(|expires| expires > now_ms) {
            return Ok(Some(creds));
        }
        if crate::auth::refresh_state::refresh_token_is_known_rejected(
            "openai",
            &creds.refresh_token,
        ) {
            rejected.get_or_insert(creds);
        } else {
            expired.get_or_insert(creds);
        }
    }
    // Keep a rejected login visible for /login rather than treating it as
    // absent and activating an unrelated metered key.
    Ok(expired.or(rejected))
}

impl From<crate::auth::external::ExternalOAuthTokens> for CodexCredentials {
    fn from(tokens: crate::auth::external::ExternalOAuthTokens) -> Self {
        Self {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            id_token: None,
            account_id: None,
            expires_at: Some(tokens.expires_at),
        }
    }
}

pub(in crate::auth) fn label_for_refresh_token(refresh_token: &str) -> Result<Option<String>> {
    anyhow::ensure!(
        !refresh_token.trim().is_empty(),
        "No refresh token. Run /login openai."
    );
    Ok(load_auth_file()?
        .openai_accounts
        .into_iter()
        .find(|account| account.refresh_token == refresh_token)
        .map(|account| account.label))
}

pub(in crate::auth) fn ensure_refresh_allowed(refresh_token: &str) -> Result<()> {
    crate::auth::refresh_state::ensure_refresh_allowed(
        "openai",
        refresh_token,
        "Run /login openai or `jcode login --provider openai` to sign in again.",
    )
}

/// Validate only the file just approved. A different stored account or an
/// environment API key must not make a broken import appear to succeed.
pub(crate) fn credentials_for_import(
    source: Option<crate::auth::external::ExternalAuthSource>,
) -> Result<CodexCredentials> {
    let creds = if let Some(source) = source {
        crate::auth::external::openai_oauth_tokens_from(source)
            .context("No OpenAI OAuth tokens found in the selected source")?
            .into()
    } else {
        anyhow::ensure!(legacy_auth_allowed(), "Codex import requires approval");
        let file = load_legacy_auth_file()?;
        let Some(tokens) = file.tokens else {
            return legacy_api_key_credentials(file);
        };
        credentials_from_legacy_tokens(&tokens)
    };
    anyhow::ensure!(
        !creds.access_token.trim().is_empty() && !creds.refresh_token.trim().is_empty(),
        "Incomplete ChatGPT login. Run /login openai."
    );
    if creds
        .expires_at
        .is_some_and(|expiry| expiry <= chrono::Utc::now().timestamp_millis())
    {
        ensure_refresh_allowed(&creds.refresh_token)?;
    }
    Ok(creds)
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

fn load_jcode_credentials() -> Result<Option<CodexCredentials>> {
    let auth = load_auth_file()?;
    if auth.openai_accounts.is_empty() {
        return Ok(None);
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

    Ok(Some(credentials_from_account(account)))
}

fn load_legacy_oauth_credentials() -> Result<Option<CodexCredentials>> {
    if !legacy_auth_allowed() || !legacy_auth_source_exists() {
        return Ok(None);
    }
    Ok(load_legacy_auth_file()?
        .tokens
        .as_ref()
        .map(credentials_from_legacy_tokens))
}

fn load_legacy_api_key_credentials() -> Result<CodexCredentials> {
    legacy_api_key_credentials(load_legacy_auth_file()?)
}

fn legacy_api_key_credentials(file: LegacyAuthFile) -> Result<CodexCredentials> {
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
    crate::provider_catalog::load_api_key_from_env_or_config("OPENAI_API_KEY", "openai.env")
}
