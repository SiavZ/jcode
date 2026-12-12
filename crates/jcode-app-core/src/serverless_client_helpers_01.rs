// Purpose: Keep serverless client helpers in bounded source units.
impl LiveRelay {

    /// The part of the final reply not yet shown live.
    fn final_rest(&mut self, reply: String) -> String {
        if !self.shown_any {
            return reply;
        }
        if let Some(rest) = reply.strip_prefix(self.segment.as_str()) {
            return rest.to_string();
        }
        if self.segment.trim() == reply.trim() {
            return String::new();
        }
        // The final reply diverged from the live text (e.g. a retry); append
        // it rather than lose content.
        format!("\n\n{reply}")
    }
}


fn is_raw_ip_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or(host);
    host.parse::<std::net::IpAddr>().is_ok()
}


fn build_client(gateway_url: &str, deadline: Option<Duration>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(30));
    if let Some(deadline) = deadline {
        builder = builder.timeout(deadline);
    } else {
        // Never redirect a grant or replay a turn POST behind the caller's back.
        builder = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
    }
    if is_raw_ip_https(gateway_url) {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder.build().context("failed to build HTTP client")
}


async fn refresh_local_oauth_accounts() {
    futures::join!(
        refresh_local_claude_accounts(),
        refresh_local_openai_accounts()
    );
}


async fn refresh_local_openai_accounts() {
    if provider_hidden("openai", &crate::config::config().provider.hidden_providers) {
        return;
    }
    let Ok(accounts) = crate::auth::codex::list_accounts() else {
        return;
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let candidates = accounts.into_iter().filter(|account| {
        claude_bootstrap_refresh_needed(
            account.expires_at.unwrap_or(0),
            &account.refresh_token,
            now_ms,
        )
    });
    refresh_bootstrap_accounts(
        candidates,
        CLAUDE_BOOTSTRAP_REFRESH_TIMEOUT,
        |account| async move {
            crate::auth::oauth::refresh_openai_tokens_for_account(
                &account.refresh_token,
                &account.label,
            )
            .await
            .map(|_| ())
        },
    )
    .await;
}


async fn refresh_local_claude_accounts() {
    // Hidden credentials must not trigger network activity either.
    if provider_hidden(
        "anthropic",
        &crate::config::config().provider.hidden_providers,
    ) {
        return;
    }
    let Ok(accounts) = crate::auth::claude::list_accounts() else {
        return;
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let candidates = accounts.into_iter().filter(|account| {
        claude_bootstrap_refresh_needed(account.expires, &account.refresh, now_ms)
    });
    refresh_bootstrap_accounts(
        candidates,
        CLAUDE_BOOTSTRAP_REFRESH_TIMEOUT,
        |account| async move {
            crate::auth::oauth::refresh_claude_tokens_for_account(&account.refresh, &account.label)
                .await
                .map(|_| ())
        },
    )
    .await;
}


async fn refresh_bootstrap_accounts<A, F, Fut>(
    accounts: impl IntoIterator<Item = A>,
    timeout: Duration,
    refresh: F,
) where
    F: Fn(A) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    // Independent accounts refresh concurrently, so a slow or broken account
    // cannot consume the startup budget for every other account. Failures never
    // delete credentials: collection reloads all successful and still-live ones.
    // Do not log OAuth errors, which can contain credential-bearing responses.
    use futures::StreamExt;
    futures::stream::iter(accounts)
        .map(|account| tokio::time::timeout(timeout, refresh(account)))
        .buffer_unordered(2)
        .for_each(|_| async {})
        .await;
}


/// Collect the user's local BYOK provider keys from environment variables and
/// saved local Jcode OAuth/auth files so they can be imported into the
/// out-of-process `AuthProxy` vault for this session. Platform inference is
/// never provided.
pub fn collect_local_byok_credentials() -> HashMap<String, String> {
    collect_local_byok_credentials_with_keys().0
}


/// Like [`collect_local_byok_credentials`], plus the account-pool key of each
/// uploaded slot in slot order (see [`SERVERLESS_VAULT_KEYS_ENV`]).
pub fn collect_local_byok_credentials_with_keys() -> (HashMap<String, String>, Vec<String>) {
    let (credentials, keys, _) = collect_local_byok_upload();
    (credentials, keys)
}


fn collect_local_byok_upload() -> (
    HashMap<String, String>,
    Vec<String>,
    std::collections::HashSet<String>,
) {
    let mut creds = HashMap::new();
    let mut api_slots = std::collections::HashSet::new();
    let mut keys: HashMap<String, String> = HashMap::new();
    // API keys are collected separately and appended after OAuth account
    // slots: an API key must not shadow the user's subscription accounts.
    let api_keys = local_byok_api_keys();
    // Saved multi-account logins: import a non-exhausted account as the
    // primary slot and the rest as `<provider>#N` alternates the runtime
    // rotates through on rate limits. Known-exhausted accounts go last.
    if let Ok(accounts) = crate::auth::claude::list_accounts() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let usable: Vec<(String, String)> = accounts
            .into_iter()
            .filter(|a| a.expires > now_ms && !a.access.trim().is_empty())
            .map(|a| (a.label, a.access))
            .collect();
        insert_account_slots(
            &mut creds,
            &mut keys,
            "anthropic",
            "claude",
            crate::auth::claude::active_account_label(),
            usable,
            |label| {
                crate::usage::account_known_exhausted(
                    crate::usage::MultiAccountProviderKind::Anthropic,
                    label,
                )
            },
        );
    }
    if let Ok(accounts) = crate::auth::codex::list_accounts() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let usable: Vec<(String, String)> = accounts
            .into_iter()
            .filter(|a| {
                !a.access_token.trim().is_empty() && oauth_upload_is_live(a.expires_at, now_ms)
            })
            .map(|a| (a.label, a.access_token))
            .collect();
        insert_account_slots(
            &mut creds,
            &mut keys,
            "openai",
            "openai",
            crate::auth::codex::active_account_label(),
            usable,
            |label| {
                crate::usage::account_known_exhausted(
                    crate::usage::MultiAccountProviderKind::OpenAI,
                    label,
                )
            },
        );
    }
    if !creds.contains_key("anthropic")
        && let Ok(c) = crate::auth::claude::load_credentials()
        && c.expires_at > chrono::Utc::now().timestamp_millis()
        && !c.access_token.trim().is_empty()
    {
        creds.insert("anthropic".to_string(), c.access_token);
        keys.insert("anthropic".to_string(), "claude".to_string());
    }
    if !creds.contains_key("openai")
        && let Ok(c) = crate::auth::codex::load_credentials()
        && oauth_upload_is_live(c.expires_at, chrono::Utc::now().timestamp_millis())
        && !c.access_token.trim().is_empty()
    {
        creds.insert("openai".to_string(), c.access_token);
        keys.insert("openai".to_string(), "openai".to_string());
    }
    if !creds.contains_key("gemini")
        && let Ok(t) = crate::auth::gemini::load_tokens()
        && !t.access_token.trim().is_empty()
    {
        creds.insert("gemini".to_string(), t.access_token);
    }
    for (provider, key) in api_keys {
        let pool_key = match provider.as_str() {
            "anthropic" | "openai" => format!("{provider}-api"),
            other => other.to_string(),
        };
        let slot = append_slot(&mut creds, &mut keys, &provider, key, pool_key);
        api_slots.insert(slot);
    }
    // Respect `[provider] hidden_providers`: never ship a hidden provider's
    // credentials to the runtime vault.
    let hidden = &crate::config::config().provider.hidden_providers;
    creds.retain(|slot, _| !provider_hidden(slot, hidden));
    let mut slots: Vec<&String> = creds.keys().collect();
    slots.sort_by_key(|slot| slot_order(slot));
    let ordered = slots
        .into_iter()
        .map(|slot| {
            keys.get(slot)
                .cloned()
                .unwrap_or_else(|| slot.split('#').next().unwrap_or(slot).to_string())
        })
        .collect();
    (creds, ordered, api_slots)
}


/// Use the same saved-key resolver as local providers, not just the process
/// environment. `/login` stores keys in config files without exporting them.
fn local_byok_api_keys() -> Vec<(String, String)> {
    [
        ("anthropic", "ANTHROPIC_API_KEY", "anthropic.env"),
        ("openai", "OPENAI_API_KEY", "openai.env"),
        ("openrouter", "OPENROUTER_API_KEY", "openrouter.env"),
        ("gemini", "GEMINI_API_KEY", "gemini.env"),
    ]
    .into_iter()
    .filter_map(|(provider, env_key, file)| {
        crate::provider_catalog::load_api_key_from_env_or_config(env_key, file)
            .map(|key| (provider.to_string(), key))
    })
    .collect()
}


/// Sort key: provider name, then slot index (primary = 1, `#N` = N).
fn slot_order(slot: &str) -> (String, usize) {
    match slot.split_once('#') {
        Some((base, n)) => (base.to_string(), n.parse().unwrap_or(usize::MAX)),
        None => (slot.to_string(), 1),
    }
}


/// Insert `secret` as the provider's primary slot, or as the next free
/// `<provider>#N` alternate when the primary is taken.
fn append_slot(
    creds: &mut HashMap<String, String>,
    keys: &mut HashMap<String, String>,
    provider: &str,
    secret: String,
    pool_key: String,
) -> String {
    let slot = if !creds.contains_key(provider) {
        provider.to_string()
    } else {
        let mut n = 2;
        while creds.contains_key(&format!("{provider}#{n}")) {
            n += 1;
        }
        format!("{provider}#{n}")
    };
    keys.insert(slot.clone(), pool_key);
    creds.insert(slot.clone(), secret);
    slot
}


fn provider_hidden(slot: &str, hidden: &[String]) -> bool {
    let base = slot.split('#').next().unwrap_or(slot);
    hidden.iter().any(|h| {
        let h = h.trim().to_ascii_lowercase();
        h == base || (h == "claude" && base == "anthropic")
    })
}


/// Order saved accounts (active first unless known exhausted, exhausted
/// last) and insert them as `provider`, `provider#2`, `provider#3`, ...
fn insert_account_slots(
    creds: &mut HashMap<String, String>,
    keys: &mut HashMap<String, String>,
    provider: &str,
    pool_provider: &str,
    active: Option<String>,
    accounts: Vec<(String, String)>,
    exhausted: impl Fn(&str) -> bool,
) {
    let mut ordered: Vec<(bool, bool, String, String)> = accounts
        .into_iter()
        .map(|(label, secret)| {
            let is_active = active.as_deref() == Some(label.as_str());
            (exhausted(&label), !is_active, label, secret)
        })
        .collect();
    // Stable: non-exhausted before exhausted, then active before others.
    ordered.sort_by_key(|(ex, not_active, _, _)| (*ex, *not_active));
    for (_, _, label, secret) in ordered {
        let pool_key = crate::auth::account_pool::account_key(pool_provider, Some(&label));
        append_slot(creds, keys, provider, secret, pool_key);
    }
}

/// Exchange a Jcode account token (+ optional BYOK credentials) for a signed
/// `X-Jcode-Tenant-Grant` from `POST /v1/auth/exchange`.
pub async fn exchange_grant(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    credentials: HashMap<String, String>,
) -> Result<GrantExchange> {
    exchange_grant_with_routing(gateway_url, account_token, provider, credentials, None).await
}


/// Exchange credentials together with a local routing policy snapshot.
pub async fn exchange_grant_with_routing(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    credentials: HashMap<String, String>,
    routing: Option<jcode_provider_core::VaultRoutingManifest>,
) -> Result<GrantExchange> {
    jcode_serverless::gateway::validate_byok_snapshot(&credentials)?;
    let client = build_http_client(gateway_url)?;
    if routing.is_some() {
        routing_capability::require_routing_capability(&client, gateway_url).await?;
    }
    let url = format!("{}/v1/auth/exchange", gateway_url.trim_end_matches('/'));
    let mut body = serde_json::json!({
        "account_token": account_token,
        "provider": provider,
        "credentials": credentials,
    });
    // Cosmetic operator metadata, never an authentication or routing input.
    if let Some(email) = crate::provider_catalog::load_env_value_from_env_or_config(
        crate::subscription_catalog::JCODE_ACCOUNT_EMAIL_ENV,
        crate::subscription_catalog::JCODE_ENV_FILE,
    )
    .filter(|email| !email.trim().is_empty())
    {
        body["account_email"] = serde_json::Value::String(email.trim().to_owned());
    }
    if let Some(routing) = routing {
        let oauth_credentials =
            credential_lifecycle::collect_oauth_credentials(&credentials, &routing);
        if !oauth_credentials.is_empty() {
            body["oauth_credentials"] = serde_json::to_value(oauth_credentials)?;
        }
        body["routing"] = serde_json::to_value(routing)?;
    }
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("could not reach serverless gateway at {url}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp
            .text()
            .await
            .unwrap_or_else(|error| format!("<could not read error response: {error}>"));
        anyhow::bail!("auth exchange failed ({status}): {}", body.trim());
    }
    resp.json::<GrantExchange>()
        .await
        .context("invalid JSON from /v1/auth/exchange")
}


/// Execute a single turn on `POST /v1/sessions/<session_id>/turn`.
pub async fn send_turn(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
) -> Result<String> {
    send_turn_with_context(gateway_url, session_id, grant, provider, prompt, None).await
}


/// Execute a turn with native history, system override, and current attachments.
pub async fn send_turn_with_context(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
    context: Option<jcode_serverless::gateway::TurnContext>,
) -> Result<String> {
    send_turn_detailed(
        gateway_url,
        session_id,
        grant,
        provider,
        prompt,
        context,
        None,
    )
    .await
    .map(|(reply, _)| reply)
}


/// OAuth label inside a vault account key (`claude:work` -> `work`). API-key
/// and unlabeled slots carry no saved OAuth account.
fn served_oauth_label(account_key: &str) -> Option<String> {
    let (prefix, label) = account_key.split_once(':')?;
    matches!(prefix, "claude" | "openai")
        .then(|| label.trim())
        .filter(|label| !label.is_empty())
        .map(str::to_string)
}
fn turn_plan_title(session_id: &str) -> Option<String> {
    // Session IDs can be supplied by the CLI and the todo store uses them as
    // filenames. Only look up IDs accepted by the gateway.
    if !jcode_serverless::gateway::valid_session_id(session_id) {
        return None;
    }
    bounded_plan_title(crate::todo::load_plan(session_id).map_or_else(|error| { crate::logging::warn(&format!("Turn plan title unavailable: {error}")); None }, Some)?.title.as_deref())
}
