// Purpose: Check for a matching local email and try eligible ID tokens before requesting a code.
// Invariants: Match the asserted address and freshness before proof. Refresh only Jcode accounts and leave external logins untouched.
// Outbound module/file tree:
// crates/jcode-base/src/account_login/local_identity.rs
// ├── crates/jcode-base/src/account_login.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/account_login/local_identity.rs
// ├── crates/jcode-base/src/account_login.rs
// └── crates/jcode-base/src/account_login/tests.rs
use super::{AccountLoginError, ApprovedLogin, subscription_api};

/// Sign in as `email` without a code, by presenting an id token from a tool
/// already signed in with that email on this machine: Codex or Jcode's own
/// ChatGPT login (OpenAI), or Jcode's Gemini/Antigravity login (Google).
/// Only id tokens are sent; they assert identity and cannot call any API.
/// Cheapest sources are tried first and later ones are only refreshed if
/// needed. Other tools' refresh tokens are never used, so their logins are
/// never rotated out from under them. Returns `Ok(None)` when no such login
/// exists or none is accepted, so the caller can fall back to the email code.
pub async fn sign_in_with_local_identity(
    client: &reqwest::Client,
    email: &str,
) -> Result<Option<ApprovedLogin>, AccountLoginError> {
    let api_base = subscription_api::configured_api_base();
    let wanted = email.trim().to_lowercase();
    let try_token = |provider: &'static str, id_token: String| {
        let api_base = api_base.clone();
        let wanted = wanted.clone();
        async move {
            if !id_token_fresh_for(&id_token, &wanted) {
                return None;
            }
            match subscription_api::sign_in_with_token_proof(client, &api_base, provider, &id_token)
                .await
            {
                Ok(key) if key.email.trim().eq_ignore_ascii_case(&wanted) => Some(ApprovedLogin {
                    api_key: key.api_key,
                    account_id: key.account_id,
                    email: key.email,
                    tier: key.tier,
                    status: key.status,
                }),
                Ok(_) => None,
                Err(error) => {
                    crate::logging::info(&format!(
                        "token-proof sign-in via {provider} not accepted: {error}"
                    ));
                    None
                }
            }
        }
    };

    // 1. Unexpired id tokens already on disk.
    let codex_cli = local_codex_id_token();
    if let Some(token) = codex_cli
        && let Some(approved) = try_token("openai", token).await
    {
        return Ok(Some(approved));
    }
    let accounts: Vec<_> = crate::auth::codex::list_accounts()
        .unwrap_or_else(|_| {
            crate::logging::warn("Saved OpenAI accounts unavailable for identity selection");
            Vec::new()
        })
        .into_iter()
        .filter(|account| {
            account
                .id_token
                .as_deref()
                .and_then(crate::auth::codex::extract_email)
                .is_some_and(|e| e.eq_ignore_ascii_case(&wanted))
        })
        .collect();
    for account in &accounts {
        if let Some(token) = account.id_token.clone()
            && let Some(approved) = try_token("openai", token).await
        {
            return Ok(Some(approved));
        }
    }

    // 2. Refresh Jcode's own logins for a new id token.
    for account in &accounts {
        if let Ok(tokens) = crate::auth::oauth::refresh_openai_tokens_for_account(
            &account.refresh_token,
            &account.label,
        )
        .await
            && let Some(token) = tokens.id_token
            && let Some(approved) = try_token("openai", token).await
        {
            return Ok(Some(approved));
        }
    }
    if let Ok((_, token)) = crate::auth::gemini::fresh_id_token().await
        && let Some(approved) = try_token("google", token).await
    {
        return Ok(Some(approved));
    }
    if let Ok((_, token)) = crate::auth::antigravity::fresh_id_token().await
        && let Some(approved) = try_token("google", token).await
    {
        return Ok(Some(approved));
    }
    Ok(None)
}

/// Whether `token` is an unexpired id token whose email claim is `email`.
pub(super) fn id_token_fresh_for(token: &str, email: &str) -> bool {
    let Some(claims) = crate::auth::codex::decode_jwt_payload(token) else {
        return false;
    };
    let now = chrono::Utc::now().timestamp();
    claims["exp"].as_i64().is_some_and(|exp| exp > now + 60)
        && claims["email"]
            .as_str()
            .is_some_and(|e| e.trim().eq_ignore_ascii_case(email))
}

/// Offline check: whether `sign_in_with_local_identity` has a login it could
/// try for `email`. Used by onboarding rehearsals, which must not mint keys.
pub fn has_local_identity_for(email: &str) -> bool {
    let wanted = email.trim().to_lowercase();
    let matches = |e: Option<String>| e.is_some_and(|e| e.trim().eq_ignore_ascii_case(&wanted));
    let codex_cli = local_codex_id_token();
    codex_cli.is_some_and(|t| id_token_fresh_for(&t, &wanted))
        || crate::auth::codex::list_accounts()
            .unwrap_or_else(|_| {
                crate::logging::warn("Saved OpenAI accounts unavailable for identity selection");
                Vec::new()
            })
            .iter()
            .any(|a| {
                matches(
                    a.id_token
                        .as_deref()
                        .and_then(crate::auth::codex::extract_email),
                )
            })
        || matches(
            crate::auth::gemini::load_tokens()
                .map_or_else(
                    |_| {
                        crate::logging::warn(
                            "Saved OAuth identity unavailable for account onboarding",
                        );
                        None
                    },
                    Some,
                )
                .and_then(|t| t.email),
        )
        || matches(
            crate::auth::antigravity::load_tokens()
                .map_or_else(
                    |_| {
                        crate::logging::warn(
                            "Saved OAuth identity unavailable for account onboarding",
                        );
                        None
                    },
                    Some,
                )
                .and_then(|t| t.email),
        )
}

// Optional CLI identity: absent is normal; unreadable or malformed data is visible without secrets.
fn local_codex_id_token() -> Option<String> {
    let path = match crate::storage::user_home_path(".codex/auth.json") {
        Ok(path) => path,
        Err(_) => {
            crate::logging::warn("Local OpenAI identity home could not be resolved");
            return None;
        }
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            crate::logging::warn("Local OpenAI identity file could not be read");
            return None;
        }
    };
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => {
            crate::logging::warn("Local OpenAI identity file is malformed");
            return None;
        }
    };
    value
        .pointer("/tokens/id_token")?
        .as_str()
        .map(str::to_owned)
}
