// Purpose: Fetch Claude quota and convert refreshed credentials and structured windows into reports.
// Invariants: Share probes by credential and persist throttle hints before reading a failed body.
// Outbound module/file tree:
// crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/banked.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: Anthropic OAuth API [runtime]
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// └── crates/jcode-base/src/usage/tasks.rs
use super::*;

pub(super) async fn fetch_anthropic_usage_data(
    access_token: String,
    cache_key: String,
) -> Result<UsageData> {
    flight::fetch(cache_key.clone(), || {
        fetch_anthropic_usage_data_uncached(access_token, cache_key, USAGE_URL)
    })
    .await
}

pub(super) async fn fetch_anthropic_usage_data_uncached(
    access_token: String,
    cache_key: String,
    url: &str,
) -> Result<UsageData> {
    let mut request_log = flight::RequestLog::new(&cache_key);
    let probe_started = recovery::begin_probe();
    let client = crate::provider::shared_http_client();
    let response = crate::provider::anthropic::apply_oauth_attribution_headers(
        client
            .get(url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header(
                "User-Agent",
                crate::provider::anthropic::CLAUDE_CLI_USER_AGENT,
            )
            .header("Authorization", format!("Bearer {}", access_token))
            .header("anthropic-beta", "oauth-2025-04-20"),
        &crate::provider::anthropic::new_oauth_request_id(),
    )
    .send()
    .await;

    let response = match response {
        Ok(response) => response,
        Err(e) => {
            return cache_anthropic_usage_failure(
                cache_key,
                format!("Failed to fetch usage data: {}", e),
            );
        }
    };

    let retry_after = match response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .map(|v| v.to_str())
    {
        Some(Ok(value)) => Some(value),
        _ => None,
    };
    request_log.received(response.status().as_u16(), retry_after);
    if !response.status().is_success() {
        let status = response.status();
        // Cache the status immediately: a stalled error body must not discard
        // a received 429 when an outer timeout cancels the request.
        let message = format!("Usage API error ({})", status);
        return cache_anthropic_usage_failure_with_hint(cache_key, message, retry_after);
    }

    let data: UsageResponse = match response.json().await {
        Ok(data) => data,
        Err(error) => {
            return cache_anthropic_usage_failure(
                cache_key,
                format!("Failed to parse usage response: {error}"),
            );
        }
    };

    let quota_known = data
        .five_hour
        .as_ref()
        .and_then(|window| window.utilization)
        .is_some()
        && data
            .seven_day
            .as_ref()
            .and_then(|window| window.utilization)
            .is_some();
    let reset_status = serde_json::json!({ "juniper_tide": data.juniper_tide });
    let usage = UsageData {
        five_hour: data
            .five_hour
            .as_ref()
            .and_then(|w| w.utilization)
            .map(usage_percent_to_ratio)
            .unwrap_or(0.0),
        five_hour_resets_at: data.five_hour.as_ref().and_then(|w| w.resets_at.clone()),
        seven_day: data
            .seven_day
            .as_ref()
            .and_then(|w| w.utilization)
            .map(usage_percent_to_ratio)
            .unwrap_or(0.0),
        seven_day_resets_at: data.seven_day.as_ref().and_then(|w| w.resets_at.clone()),
        seven_day_opus: data
            .seven_day_opus
            .as_ref()
            .and_then(|w| w.utilization)
            .map(usage_percent_to_ratio),
        model_scoped: data
            .limits
            .into_iter()
            .filter(|limit| limit.kind.as_deref() == Some("weekly_scoped"))
            .filter_map(|limit| {
                let model_name = limit.scope?.model?.display_name?;
                Some(ModelScopedUsageWindow {
                    model_name,
                    utilization: usage_percent_to_ratio(limit.percent?),
                    resets_at: limit.resets_at,
                })
            })
            .collect(),
        extra_usage_enabled: data
            .extra_usage
            .as_ref()
            .and_then(|e| e.is_enabled)
            .unwrap_or(false),
        fetched_at: Some(Instant::now()),
        last_success_at: Some(Instant::now()),
        refresh_after: None,
        last_error: None,
    };

    if anthropic_usage_cache_key(&access_token, None) == cache_key
        && quota_known
        && !usage.is_stale()
    {
        let has_headroom = [usage.five_hour, usage.seven_day]
            .into_iter()
            .chain(usage.seven_day_opus)
            .chain(usage.model_scoped.iter().map(|window| window.utilization))
            .all(|ratio| ratio.is_finite() && (0.0..0.99).contains(&ratio));
        let recovered = (|| -> Result<()> {
            let _lock = auth::account_store::lock_home_store("auth.json")?;
            for account in auth::claude::list_accounts()? {
                if account.access == access_token {
                    recovery::record_probe_outcome(
                        "claude",
                        &account.label,
                        probe_started,
                        has_headroom,
                    );
                }
            }
            Ok(())
        })();
        if let Err(error) = recovered {
            crate::logging::debug(&format!(
                "Could not reconcile Claude quota recovery: {error:#}"
            ));
        }
    }
    let usage = disk_cache::store_success_with_reset_status(&cache_key, &usage, Some(reset_status));
    store_anthropic_usage(cache_key, usage.clone());
    Ok(usage)
}

pub(super) async fn fetch_anthropic_usage_for_token(
    display_name: String,
    access_token: String,
    refresh_token: String,
    account_label: String,
    expires_at: i64,
) -> ProviderUsage {
    let accounts = match auth::claude::list_accounts_with_refresh_sources() {
        Ok(accounts) => accounts,
        Err(error) => {
            return ProviderUsage {
                provider_name: display_name,
                error: Some(error.to_string()),
                ..Default::default()
            };
        }
    };
    let mut matches = accounts
        .into_iter()
        .filter(|(account, _)| account.access == access_token && account.refresh == refresh_token);
    let first = matches.next();
    if matches.next().is_some() {
        return ProviderUsage {
            provider_name: display_name,
            error: Some("Claude usage source is ambiguous".into()),
            ..Default::default()
        };
    }
    let source = first.map(|(_, source)| source);
    let source = match source {
        Some(source) => Ok(source),
        None => {
            auth::claude::ExternalClaudeRefreshSource::capture_tokens(&access_token, &refresh_token)
                .map(auth::claude::ClaudeRefreshSource::External)
        }
    };
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            return ProviderUsage {
                provider_name: display_name,
                error: Some(error.to_string()),
                ..Default::default()
            };
        }
    };
    fetch_anthropic_usage_for_source(
        display_name,
        auth::claude::ClaudeCredentials {
            access_token,
            refresh_token,
            expires_at,
            scopes: Vec::new(),
            subscription_type: None,
        },
        Some(account_label),
        source,
    )
    .await
}

pub(super) async fn fetch_anthropic_usage_for_source(
    display_name: String,
    credentials: auth::claude::ClaudeCredentials,
    account_label: Option<String>,
    source: auth::claude::ClaudeRefreshSource,
) -> ProviderUsage {
    fetch_anthropic_usage_with(
        display_name,
        credentials,
        account_label,
        source,
        |refresh, source| async move {
            auth::oauth::refresh_claude_tokens_from_source(&refresh, &source).await
        },
        |token, key| async move { fetch_anthropic_usage_data(token, key).await },
    )
    .await
}

pub(super) async fn fetch_anthropic_usage_with<R, RF, P, PF>(
    display_name: String,
    credentials: auth::claude::ClaudeCredentials,
    account_label: Option<String>,
    source: auth::claude::ClaudeRefreshSource,
    refresh: R,
    probe: P,
) -> ProviderUsage
where
    R: FnOnce(String, auth::claude::ClaudeRefreshSource) -> RF,
    RF: std::future::Future<Output = Result<auth::oauth::OAuthTokens>>,
    P: FnOnce(String, String) -> PF,
    PF: std::future::Future<Output = Result<UsageData>>,
{
    let account_label = account_label.unwrap_or_else(|| "default".into());
    let initial_key = anthropic_usage_cache_key(&credentials.access_token, Some(&account_label));
    let cached = cached_or_shared_anthropic_usage(&initial_key);
    let now = chrono::Utc::now().timestamp_millis();
    let access_token = if cached.is_none()
        && credentials.expires_at < now + 300_000
        && !credentials.refresh_token.is_empty()
    {
        match refresh(credentials.refresh_token, source).await {
            Ok(tokens) => tokens.access_token,
            Err(error) if credentials.expires_at < now => {
                return ProviderUsage {
                    provider_name: display_name,
                    error: Some(anthropic_response::credential_error(error).to_string()),
                    ..Default::default()
                };
            }
            Err(_) => credentials.access_token,
        }
    } else {
        credentials.access_token
    };
    let cache_key = anthropic_usage_cache_key(&access_token, Some(&account_label));
    let usage = match cached {
        Some(data) => Ok(data),
        None => probe(access_token.clone(), cache_key).await,
    };
    match usage {
        Ok(data) => {
            let mut report = provider_report_from_usage_data(display_name, &data);
            // Availability can be inspected before reaching the five-hour wall.
            // Looking it up is read-only and does not imply a reset can be spent.
            if report.error.is_none() {
                // External Claude Code logins report as "default" but are not
                // stored accounts. Pin those to the default scope instead.
                let stored = auth::claude::list_accounts().is_ok_and(|accounts| {
                    accounts
                        .iter()
                        .any(|account| account.label == account_label)
                });
                let (offer, ineligible) = super::anthropic_reset::cached_limit_reset_offer(
                    &access_token,
                    stored.then_some(account_label.as_str()),
                );
                super::banked::record_anthropic_offer(&account_label, offer.as_ref());
                report.anthropic_limit_reset = offer;
                if ineligible {
                    report
                        .extra_info
                        .push(("Session resets".into(), "Not eligible".into()));
                }
            }
            report
        }
        Err(e) => ProviderUsage {
            provider_name: display_name,
            error: Some(e.to_string()),
            ..Default::default()
        },
    }
}
