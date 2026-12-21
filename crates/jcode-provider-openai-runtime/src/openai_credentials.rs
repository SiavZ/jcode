// Purpose: Synchronize selected OpenAI credentials and guard refresh publication.
// Invariants: Reconcile the stored login under the cache lock before publishing a rotation. Preserve a replacement login and reload capabilities from its scope.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs

//! Purpose: Synchronize selected OpenAI credentials and guard refresh publication.

use super::*;

/// Access tokens this process minted by refreshing a stored credential, mapped
/// to the stored refresh token they were minted from. Refreshes of jcode-stored
/// accounts are persisted, but a refresh of an external login (for example
/// `~/.codex/auth.json`) is not, so the cache legitimately differs from the
/// store and must not be reverted to the rotated-away stored token.
static REFRESHED_FROM: LazyLock<StdMutex<HashMap<String, CodexCredentials>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

fn record_refreshed_from(access_token: &str, source: &CodexCredentials) {
    let mut map = REFRESHED_FROM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if map.len() > 64 {
        map.clear();
    }
    map.insert(access_token.to_string(), source.clone());
}

fn same_login(a: &CodexCredentials, b: &CodexCredentials) -> bool {
    a.access_token == b.access_token
        && a.refresh_token == b.refresh_token
        && (a.account_id.is_none() || b.account_id.is_none() || a.account_id == b.account_id)
}

fn was_refreshed_from(access_token: &str, stored: &CodexCredentials) -> bool {
    REFRESHED_FROM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(access_token)
        .is_some_and(|source| same_login(source, stored))
}

pub(crate) fn adopt_stored(cached: &mut CodexCredentials, stored: CodexCredentials) {
    if was_refreshed_from(&cached.access_token, &stored) {
        cached.account_id = stored.account_id.or_else(|| cached.account_id.clone());
    } else {
        *cached = stored;
    }
}

pub(crate) fn sync_locked(
    mode: OpenAICredentialMode,
    account_pin: &AccountPinSlot,
    cached: &mut CodexCredentials,
) -> Result<()> {
    let oauth = mode == OpenAICredentialMode::OAuth
        || (mode == OpenAICredentialMode::Auto
            && (OpenAIProvider::is_chatgpt_mode(cached)
                || (cached.access_token.is_empty() && account_pin.get().is_some())));
    let stored = if mode == OpenAICredentialMode::Auto
        && cached.access_token.is_empty()
        && account_pin.get().is_none()
    {
        jcode_base::auth::codex::load_credentials()
    } else if oauth {
        load_scoped_openai_oauth_credentials(account_pin).map(|(creds, _)| creds)
    } else {
        jcode_base::auth::codex::load_api_key_credentials()
    };
    match stored {
        Ok(stored) => adopt_stored(cached, stored),
        Err(error)
            if (oauth && account_pin.get().is_some())
                || cached.access_token.is_empty()
                || (mode == OpenAICredentialMode::ApiKey
                    && OpenAIProvider::is_chatgpt_mode(cached))
                || (mode == OpenAICredentialMode::OAuth
                    && !OpenAIProvider::is_chatgpt_mode(cached)) =>
        {
            return Err(error);
        }
        // Explicit credentials may be supplied without a corresponding local file.
        Err(_) => {}
    }
    Ok(())
}

pub(crate) async fn sync_selected_credentials(
    mode: OpenAICredentialMode,
    credentials: &Arc<RwLock<CodexCredentials>>,
    account_pin: &AccountPinSlot,
) -> Result<()> {
    sync_locked(mode, account_pin, &mut *credentials.write().await)
}

pub(crate) async fn sync_with_stored_credentials(
    credentials: &Arc<RwLock<CodexCredentials>>,
    account_pin: &AccountPinSlot,
) -> Result<()> {
    sync_selected_credentials(OpenAICredentialMode::Auto, credentials, account_pin).await
}

pub(crate) async fn openai_access_token(
    credentials: &Arc<RwLock<CodexCredentials>>,
    account_pin: &AccountPinSlot,
) -> anyhow::Result<String> {
    sync_with_stored_credentials(credentials, account_pin).await?;
    let (access_token, refresh_token, needs_refresh) = {
        let tokens = credentials.read().await;
        // Validate pins only for the post-sync OAuth credential snapshot. An
        // explicit API-key request must not depend on a retained OAuth login,
        // while ambiguous legacy OAuth pins still fail before bearer use.
        if (!tokens.refresh_token.is_empty() || tokens.id_token.is_some())
            && account_pin.get().is_some()
        {
            load_scoped_openai_oauth_credentials(account_pin)?;
        }
        if tokens.access_token.is_empty() {
            anyhow::bail!("OpenAI access token is empty");
        }

        let now = chrono::Utc::now().timestamp_millis();
        let should_refresh = tokens.expires_at.is_some_and(|expiry| {
            expiry < now + 300_000
                && !tokens.refresh_token.is_empty()
                // A rejected refresh grant is not a rejection of the bearer.
                // Keep using it until expiry or an actual 401/403 response.
                && (expiry <= now || !jcode_base::auth::refresh_state::refresh_token_is_known_rejected(
                    "openai", &tokens.refresh_token,
                ))
        });

        (
            tokens.access_token.clone(),
            tokens.refresh_token.clone(),
            should_refresh,
        )
    };

    if !needs_refresh {
        return Ok(access_token);
    }

    if refresh_token.is_empty() {
        return Ok(access_token);
    }

    force_refresh_openai_token(credentials, account_pin, &refresh_token).await
}

/// Unconditionally refresh the OpenAI access token using the stored refresh
/// token, persisting the rotated credentials in place. Used when the server
/// rejects the current access token (401/403) even though it had not yet hit
/// its local expiry window.
pub(crate) async fn force_refresh_openai_token(
    credentials: &Arc<RwLock<CodexCredentials>>,
    account_pin: &AccountPinSlot,
    refresh_token: &str,
) -> anyhow::Result<String> {
    // Start from the stored login: if the user swapped accounts since the
    // rejected request was built, retry with the new account's token instead
    // of refreshing the old account's refresh token.
    sync_with_stored_credentials(credentials, account_pin).await?;
    {
        let current = credentials.read().await;
        if current.refresh_token != refresh_token && !current.access_token.is_empty() {
            return Ok(current.access_token.clone());
        }
    }
    // Chained refreshes of a non-persisted login keep pointing at the stored
    // refresh token they ultimately came from.
    let origin = {
        let current = credentials.read().await;
        REFRESHED_FROM
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&current.access_token)
            .cloned()
            .unwrap_or_else(|| current.clone())
    };
    // Scoped rotation, persistence, and cache commit survive caller cancellation.
    let pin = account_pin.get();
    let refresh_token = refresh_token.to_string();
    let refresh_from = refresh_token.clone();
    // Keep HTTP refresh state out of every enclosing request future, including API-key requests.
    refresh_and_commit_openai_tokens_for_pin(
        credentials,
        account_pin,
        &refresh_from,
        Box::pin(async move {
            let refreshed = match pin {
                Some(pin) => {
                    oauth::refresh_openai_tokens_scoped(
                        &refresh_token,
                        jcode_base::auth::AccountScope::Pinned(&pin),
                    )
                    .await?
                }
                None => oauth::refresh_openai_tokens(&refresh_token).await?,
            };
            record_refreshed_from(&refreshed.access_token, &origin);
            Ok(refreshed)
        }),
    )
    .await
}

/// Run rotation, persistence, and guarded cache commit as one task that
/// survives cancellation of the caller without overwriting another login.
#[cfg(test)]
pub(crate) async fn refresh_and_commit_openai_tokens(
    credentials: &Arc<RwLock<CodexCredentials>>,
    refreshed_from: &str,
    refresh: impl std::future::Future<Output = anyhow::Result<oauth::OAuthTokens>> + Send + 'static,
) -> anyhow::Result<String> {
    refresh_and_commit_openai_tokens_for_pin(
        credentials,
        &AccountPinSlot::default(),
        refreshed_from,
        refresh,
    )
    .await
}

async fn refresh_and_commit_openai_tokens_for_pin(
    credentials: &Arc<RwLock<CodexCredentials>>,
    pin: &AccountPinSlot,
    refreshed_from: &str,
    refresh: impl std::future::Future<Output = anyhow::Result<oauth::OAuthTokens>> + Send + 'static,
) -> Result<String> {
    let source = credentials.read().await.clone();
    let refreshed_from = refreshed_from.to_string();
    let credentials = Arc::clone(credentials);
    let pin = pin.clone();
    oauth::run_refresh_transaction(async move {
        let result = refresh.await;
        let mut cached = credentials.write().await;
        let mode = if OpenAIProvider::is_chatgpt_mode(&cached) {
            OpenAICredentialMode::OAuth
        } else {
            OpenAICredentialMode::ApiKey
        };
        sync_locked(mode, &pin, &mut cached)?;
        if (cached.refresh_token != refreshed_from
            || (source.account_id.is_some()
                && cached.account_id.is_some()
                && source.account_id != cached.account_id))
            && !cached.access_token.is_empty()
        {
            anyhow::ensure!(
                cached
                    .expires_at
                    .is_none_or(|expires| expires > chrono::Utc::now().timestamp_millis()),
                "OpenAI login changed to an expired credential during refresh"
            );
            return Ok(cached.access_token.clone());
        }
        let refreshed = result?;
        let account_id = refreshed
            .id_token
            .as_deref()
            .and_then(jcode_base::auth::codex::extract_account_id)
            .or_else(|| cached.account_id.clone());
        *cached = CodexCredentials {
            access_token: refreshed.access_token.clone(),
            refresh_token: refreshed.refresh_token,
            id_token: refreshed.id_token.or_else(|| cached.id_token.clone()),
            account_id,
            expires_at: Some(refreshed.expires_at),
        };
        Ok(refreshed.access_token)
    })
    .await
}

/// OAuth credential this provider instance should use: the pinned jcode
/// account when pinned, else the default resolution (identical to
/// `codex::load_oauth_credentials`). Records the resolved label on the slot.
/// A pin whose account is gone is dropped so the session follows the default.
pub(crate) fn load_scoped_openai_oauth_credentials(
    account_pin: &AccountPinSlot,
) -> anyhow::Result<(CodexCredentials, Option<String>)> {
    use jcode_base::auth::AccountScope;
    if let Some(pin) = account_pin.get() {
        match jcode_base::auth::codex::load_oauth_credentials_scoped(AccountScope::Pinned(&pin)) {
            Ok((creds, label)) => {
                account_pin.set_resolved_label(label.clone());
                return Ok((creds, label));
            }
            Err(err)
                if pin.record_id.is_none()
                    && err
                        .downcast_ref::<jcode_base::auth::account_store::PinnedAccountMissing>()
                        .is_some() =>
            {
                jcode_base::logging::warn(&format!(
                    "{err}; this session falls back to the default OpenAI account"
                ));
                account_pin.set(None);
            }
            Err(err) => return Err(err),
        }
    }
    let (creds, label) =
        jcode_base::auth::codex::load_oauth_credentials_scoped(AccountScope::Default)?;
    account_pin.set_resolved_label(
        label
            .clone()
            .or_else(jcode_base::auth::codex::default_account_label),
    );
    Ok((creds, label))
}

/// Write a finished refresh into the session cache and return the bearer the
/// caller should use.
///
/// The account can change while the refresh awaits the OAuth response. The
/// result only belongs in the cache while the cache still holds the refresh
/// token the refresh started from. Otherwise the cache now holds another
/// login (or a newer refresh of the same one), so keep it and return its
/// bearer instead of pairing the old account's token with the new account id.
#[cfg(test)]
pub(crate) async fn commit_openai_refresh(
    credentials: &Arc<RwLock<CodexCredentials>>,
    refreshed_from: &str,
    refreshed: oauth::OAuthTokens,
) -> String {
    let mut tokens = credentials.write().await;
    if tokens.refresh_token != refreshed_from && !tokens.access_token.is_empty() {
        jcode_base::logging::info(
            "OpenAI credentials changed while a token refresh was in flight; keeping the new login",
        );
        return tokens.access_token.clone();
    }
    let account_id = tokens.account_id.clone();
    let id_token = refreshed
        .id_token
        .clone()
        .or_else(|| tokens.id_token.clone());
    let new_access_token = refreshed.access_token.clone();

    *tokens = CodexCredentials {
        access_token: new_access_token.clone(),
        refresh_token: refreshed.refresh_token,
        id_token,
        account_id,
        expires_at: Some(refreshed.expires_at),
    };

    new_access_token
}

pub(crate) fn scoped_catalog_scope(
    credentials: &CodexCredentials,
    pin: &AccountPinSlot,
    endpoint: &str,
) -> String {
    if OpenAIProvider::is_chatgpt_mode(credentials) {
        if let Some(label) = pin
            .get()
            .and_then(|pin| jcode_base::auth::codex::resolve_pin(&pin))
        {
            return jcode_base::provider::openai_catalog_scope_for_endpoint(
                true,
                &label,
                CHATGPT_API_BASE,
            );
        }
        OpenAIProvider::catalog_scope_for(credentials)
    } else {
        jcode_base::provider::openai_catalog_scope_for_endpoint(
            false,
            &credentials.access_token,
            endpoint,
        )
    }
}

pub(crate) fn native_available_efforts(
    model: &str,
    efforts: &StdRwLock<HashMap<String, Vec<String>>>,
) -> Vec<&'static str> {
    let model = jcode_provider_core::model_id::canonical(model);
    if jcode_provider_core::is_openai_api_only_pro_model(&model) {
        return if model.starts_with("gpt-5-pro") {
            vec!["high", "swarm"]
        } else {
            vec!["medium", "high", "xhigh", "swarm"]
        };
    }
    let advertised = efforts
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&model)
        .cloned();
    let mut efforts =
        jcode_provider_core::reasoning::openai_model_efforts(&model, advertised.as_deref());
    jcode_provider_core::sort_reasoning_efforts(&mut efforts);
    efforts
}

pub(crate) fn reload_capabilities(
    scope: &str,
    model: &str,
    efforts: &StdRwLock<HashMap<String, Vec<String>>>,
    tiers: &StdRwLock<HashMap<String, Vec<String>>>,
    selected_effort: &StdRwLock<Option<String>>,
) {
    let mut scoped_tiers = tiers
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match jcode_base::provider::cached_openai_service_tiers_for_scope(scope) {
        Some(current) => *scoped_tiers = current,
        None => scoped_tiers.clear(),
    }
    drop(scoped_tiers);
    let mut scoped_efforts = efforts
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match jcode_base::provider::cached_openai_reasoning_efforts_for_scope(scope) {
        Some(current) => *scoped_efforts = current,
        None => scoped_efforts.clear(),
    }
    drop(scoped_efforts);
    if !is_chatgpt_web_model(model) {
        let mut selected = selected_effort
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if selected.as_ref().is_some_and(|effort| {
            !jcode_base::prompt::is_swarm_effort(effort)
                && !native_available_efforts(model, efforts).contains(&effort.as_str())
        }) {
            *selected = None;
        }
    }
}

#[cfg(test)]
#[path = "openai_credentials_tests.rs"]
mod tests;
