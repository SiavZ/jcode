// Purpose: Select a fresh grant or refresh expired and rejected access tokens under the resource lock.
// Invariants: Validate responses before mutation and compare the selected key, grant and generation before saving a rotation.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/resource.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// └── crates/jcode-base/src/mcp/remote/connection.rs
use super::*;

/// Current token, refreshing when near expiry. Known-expired credentials are
/// never returned without a successful refresh. Never opens a browser.
pub async fn access_token(url: &str) -> Result<Option<String>> {
    access_token_for(Target::url(url)).await
}

pub async fn access_token_for(target: Target<'_>) -> Result<Option<String>> {
    let Some(entry) = checked_stored(target)? else {
        return Ok(None);
    };
    if is_fresh(&entry) {
        return Ok(entry.access_token);
    }
    if entry.refresh_token.is_some() {
        return refresh(target, RefreshReason::Expired).await;
    }
    Ok(entry
        .access_token
        .filter(|token| !token.is_empty() && entry.expires_at.is_none_or(|exp| exp > now_secs())))
}

/// A 401 overrides the expiry hint. Under the cross-process lock, reuse a token
/// only if it differs from the rejected one and is fresh, otherwise force a
/// refresh. `Ok(None)` means login is needed. Never retries the rejected token.
pub async fn token_after_unauthorized(url: &str, failed: Option<&str>) -> Result<Option<String>> {
    token_after_unauthorized_for(Target::url(url), failed).await
}

pub async fn token_after_unauthorized_for(
    target: Target<'_>,
    failed: Option<&str>,
) -> Result<Option<String>> {
    refresh(target, RefreshReason::Rejected(failed.map(str::to_owned))).await
}

enum RefreshReason {
    Expired,
    Rejected(Option<String>),
}

#[derive(Deserialize)]
pub(super) struct TokenResponse {
    access_token: String,
    token_type: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    scope: Option<String>,
}

/// Slack's user-token endpoint reports `token_type: "user"` for a token that
/// MCP still sends as a Bearer credential.
fn bearer_token_type(token_type: &str) -> bool {
    token_type.eq_ignore_ascii_case("Bearer") || token_type.eq_ignore_ascii_case("user")
}

pub(super) fn apply_token(entry: &mut StoredOAuth, token: TokenResponse) -> Result<()> {
    if !bearer_token_type(&token.token_type)
        || token.access_token.is_empty()
        || token
            .access_token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        || token.refresh_token.as_deref().is_some_and(str::is_empty)
        || token.expires_in.is_some_and(|secs| secs < 0)
    {
        bail!("token endpoint returned invalid bearer credentials");
    }
    let expires_at = token
        .expires_in
        .map(|secs| {
            now_secs()
                .checked_add(secs)
                .context("token endpoint returned invalid expiry")
        })
        .transpose()?;
    entry.access_token = Some(token.access_token);
    if token.refresh_token.is_some() {
        entry.refresh_token = token.refresh_token;
    }
    entry.expires_at = expires_at;
    if token.scope.is_some() {
        entry.scope = token.scope;
    }
    Ok(())
}

pub(super) async fn post_token(
    entry: &StoredOAuth,
    resource: &str,
    mut form: Vec<(&'static str, String)>,
) -> Result<TokenResponse> {
    let endpoint = checked_url(&entry.token_endpoint, allow_loopback(resource)?)?;
    if entry
        .resource
        .as_deref()
        .is_some_and(|stored| !resource_covers(stored, resource))
    {
        bail!("stored OAuth credentials belong to a different resource");
    }
    if entry.client_id.is_empty() {
        bail!("stored OAuth client identifier is empty");
    }
    form.push(("client_id", entry.client_id.clone()));
    // Legacy stored registrations may have used client_secret_post. New login
    // explicitly registers a public client and never stores a returned secret.
    if let Some(secret) = &entry.client_secret {
        form.push(("client_secret", secret.clone()));
    }
    if !entry.legacy_auth {
        form.push((
            "resource",
            entry
                .resource
                .clone()
                .unwrap_or_else(|| canonical_resource(resource)),
        ));
    }
    let request = http_for(&endpoint)?
        .post(endpoint)
        .header(reqwest::header::ACCEPT, "application/json")
        .form(&form);
    // The builder owns the encoded body. Do not retain a second copy of the
    // token form (including secrets) while waiting for the endpoint.
    drop(form);
    let response = request
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("OAuth token request failed"))?;
    let status = response.status();
    if !status.is_success() {
        // Do not echo a body, redirect Location, error_description or reqwest
        // URL. Providers can reflect any of our secret form fields there.
        bail!("OAuth token endpoint returned HTTP {status}; login may be required");
    }
    serde_json::from_slice(&response_bytes(response).await?)
        .map_err(|_| anyhow::anyhow!("OAuth token endpoint returned invalid JSON"))
}

async fn refresh(target: Target<'_>, reason: RefreshReason) -> Result<Option<String>> {
    let url = target.url;
    let path = store_path()?;
    let (key, mut entry, revision, _refresh_guard) = loop {
        let Some((key, _)) = checked_entry(target)? else {
            return Ok(None);
        };
        // Sync logout never waits on the refresh lock. The transaction lock
        // is not held over network I/O.
        let refresh_guard = lock_refresh(&path, &key).await?;
        let _transaction = lock_store(&path).await?;
        let store = load_store_at(&path)?;
        let Some((current_key, entry)) = target
            .keys()
            .into_iter()
            .find_map(|key| store.servers.get(&key).cloned().map(|entry| (key, entry)))
        else {
            return Ok(None);
        };
        // A server login can supersede the shared fallback while we wait.
        if current_key != key {
            continue;
        }
        let reuse = match &reason {
            RefreshReason::Expired => is_fresh(&entry),
            RefreshReason::Rejected(failed) => entry.access_token != *failed && is_fresh(&entry),
        };
        if reuse {
            return Ok(entry.access_token);
        }
        let revision = generation(&store, &key);
        break (key, entry, revision, refresh_guard);
    };
    let Some(refresh_token) = entry.refresh_token.clone() else {
        return Ok(None);
    };
    let snapshot = entry.clone();
    let token = post_token(
        &entry,
        url,
        vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh_token),
        ],
    )
    .await?;
    apply_token(&mut entry, token)?;
    let _transaction = lock_store(&path).await?;
    let mut store = load_store_at(&path)?;
    let current_key = target
        .keys()
        .into_iter()
        .find(|key| store.servers.contains_key(key));
    if generation(&store, &key) == revision && store.servers.get(&key) == Some(&snapshot) {
        let access_token = entry
            .access_token
            .clone()
            .filter(|_| entry.expires_at.is_none_or(|expiry| expiry > now_secs()));
        store.servers.insert(key.clone(), entry);
        advance_generation(&mut store, &key)?;
        save_store_at(&path, &store)?;
        if current_key.as_deref() == Some(key.as_str()) {
            return Ok(access_token.filter(|current| match &reason {
                RefreshReason::Rejected(failed) => Some(current) != failed.as_ref(),
                RefreshReason::Expired => true,
            }));
        }
    }
    // A server login can change the selected account without superseding the
    // shared entry's valid rotation. Logout/new shared login still fence writes.
    Ok(current_key
        .and_then(|key| store.servers.get(&key))
        .filter(|current| is_fresh(current))
        .and_then(|current| current.access_token.clone())
        .filter(|current| match &reason {
            RefreshReason::Rejected(failed) => Some(current) != failed.as_ref(),
            RefreshReason::Expired => true,
        }))
}
