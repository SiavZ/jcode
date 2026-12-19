// Purpose: Track the staged login and its approved refresh chain during validation and owned asynchronous requests.
// Invariants: Propagate the proof only to explicitly inherited tasks and advance it only on an exact nonempty refresh match.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_cli_completion/validation.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// └── crates/jcode-base/src/auth/claude_validation_refresh_tests.rs
use super::{LoginSource, source_allowed};
use crate::auth::claude;
use anyhow::Result;
use std::sync::{Arc, Mutex};

tokio::task_local! {
    static VALIDATION_TOKENS: Arc<Mutex<ValidationGrant>>;
}

struct ValidationGrant {
    tokens: claude::ClaudeCredentials,
    source: Option<claude::ExternalClaudeRefreshSource>,
}

/// Follow successful refresh commits in this validation and its owned request tasks.
pub async fn with_validation_refreshes(
    credentials: claude::ClaudeCredentials,
    validation: impl std::future::Future<Output = Result<()>>,
) -> Result<claude::ClaudeCredentials> {
    let source = claude::ExternalClaudeRefreshSource::capture_optional(
        &credentials.access_token,
        &credentials.refresh_token,
    )?;
    track_validation(credentials, source, validation).await
}

pub async fn with_validation_refreshes_from_source(
    credentials: claude::ClaudeCredentials,
    source: LoginSource,
    validation: impl std::future::Future<Output = Result<()>>,
) -> Result<claude::ClaudeCredentials> {
    source_allowed(&source)?;
    let proof = claude::ExternalClaudeRefreshSource::capture_login(&credentials, &source)?;
    track_validation(credentials, proof, validation).await
}

async fn track_validation(
    credentials: claude::ClaudeCredentials,
    source: Option<claude::ExternalClaudeRefreshSource>,
    validation: impl std::future::Future<Output = Result<()>>,
) -> Result<claude::ClaudeCredentials> {
    let credentials = match &source {
        Some(source) => source.reload()?,
        None => credentials,
    };
    VALIDATION_TOKENS
        .scope(
            Arc::new(Mutex::new(ValidationGrant {
                tokens: credentials,
                source,
            })),
            async {
                validation.await?;
                VALIDATION_TOKENS.with(|tokens| {
                    tokens
                        .lock()
                        .map(|grant| grant.tokens.clone())
                        .map_err(|_| {
                            anyhow::anyhow!("Claude validation refresh proof lock poisoned")
                        })
                })
            },
        )
        .await
}

/// Capture before spawning; unrelated background tasks must not join the login proof.
pub fn inherit_validation_refreshes<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let tokens = VALIDATION_TOKENS.try_with(Arc::clone);
    async move {
        match tokens {
            Ok(tokens) => VALIDATION_TOKENS.scope(tokens, future).await,
            Err(_) => future.await,
        }
    }
}

pub(in crate::auth) fn validation_credentials() -> Result<Option<claude::ClaudeCredentials>> {
    let Ok(tokens) = VALIDATION_TOKENS.try_with(Arc::clone) else {
        return Ok(None);
    };
    let tokens = tokens
        .lock()
        .map_err(|_| anyhow::anyhow!("Claude validation refresh proof lock poisoned"))?
        .tokens
        .clone();
    Ok(Some(tokens))
}

pub(in crate::auth) fn validation_source() -> Result<Option<claude::ExternalClaudeRefreshSource>> {
    let Ok(grant) = VALIDATION_TOKENS.try_with(Arc::clone) else {
        return Ok(None);
    };
    let source = grant
        .lock()
        .map_err(|_| anyhow::anyhow!("Claude validation refresh proof lock poisoned"))?
        .source
        .clone();
    Ok(source)
}

pub(in crate::auth) fn validation_refresh_label() -> Result<Option<String>> {
    let Some(tokens) = validation_credentials()? else {
        return Ok(None);
    };
    let auth = claude::load_auth_file()?;
    let mut matches = auth.anthropic_accounts.iter().filter(|account| {
        account.access == tokens.access_token && account.refresh == tokens.refresh_token
    });
    let label = matches.next().map(|account| account.label.clone());
    anyhow::ensure!(
        matches.next().is_none(),
        "Claude validation login matches more than one saved account"
    );
    // Allocate without saving; refresh CAS must still check approval before committing.
    Ok(Some(match label {
        Some(label) => label,
        None => claude::next_account_label()?,
    }))
}

pub(in crate::auth) fn follow_validation_refresh(
    previous_refresh: &str,
    access: &str,
    refresh: &str,
    expires: i64,
) -> bool {
    matches!(
        VALIDATION_TOKENS.try_with(|tokens| {
            let Ok(mut grant) = tokens.lock() else {
                return false;
            };
            let tokens = &mut grant.tokens;
            if previous_refresh.trim().is_empty() || tokens.refresh_token != previous_refresh {
                return false;
            }
            tokens.access_token = access.into();
            tokens.refresh_token = refresh.into();
            tokens.expires_at = expires;
            true
        }),
        Ok(true)
    )
}
