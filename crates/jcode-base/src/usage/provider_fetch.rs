// Purpose: Fetch ChatGPT usage for saved accounts and select the active report.
// Invariants: Limit transport retries and publish quota under the generation captured before probing.
// Outbound module/file tree:
// crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: ChatGPT API [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage/openai_reset/automatic.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// └── crates/jcode-base/src/usage/tests/windows.rs
use super::*;

/// Errors where no HTTP response arrived and retrying the same request may succeed.
fn is_transient_transport_error(error: &reqwest::Error) -> bool {
    error.is_connect() || error.is_timeout() || error.is_request()
}

pub(super) fn usage_percent_from_used_limit(used: f64, limit: f64) -> f32 {
    if !used.is_finite() || !limit.is_finite() || limit <= 0.0 {
        return 0.0;
    }
    ((used.max(0.0) / limit) * 100.0) as f32
}

pub(super) fn usage_percent_from_remaining_limit(remaining: f64, limit: f64) -> f32 {
    if !remaining.is_finite() || !limit.is_finite() || limit <= 0.0 {
        return 0.0;
    }
    usage_percent_from_used_limit((limit - remaining).max(0.0), limit)
}

pub(super) async fn fetch_all_openai_usage_reports() -> Vec<ProviderUsage> {
    let accounts = auth::codex::list_accounts().unwrap_or_default();
    if !accounts.is_empty() {
        let active_label = auth::codex::active_account_label();
        let mut reports = Vec::with_capacity(accounts.len());
        for account in &accounts {
            let display_name = openai_provider_display_name(
                account.email.as_deref(),
                accounts.len(),
                active_label.as_deref() == Some(&account.label),
            );
            reports.push(
                fetch_openai_usage_for_account(
                    display_name,
                    auth::codex::CodexCredentials {
                        access_token: account.access_token.clone(),
                        refresh_token: account.refresh_token.clone(),
                        id_token: account.id_token.clone(),
                        account_id: account.account_id.clone(),
                        expires_at: account.expires_at,
                    },
                    Some(account.label.as_str()),
                )
                .await,
            );
        }
        return reports;
    }

    let creds = match auth::codex::load_credentials() {
        Ok(creds) => creds,
        Err(_) => return Vec::new(),
    };
    let is_chatgpt = !creds.refresh_token.is_empty() || creds.id_token.is_some();
    if !is_chatgpt || creds.access_token.is_empty() {
        return Vec::new();
    }

    vec![
        fetch_openai_usage_for_account(openai_provider_display_name(None, 1, true), creds, None)
            .await,
    ]
}

pub(super) async fn fetch_openai_usage_report() -> Option<ProviderUsage> {
    let reports = fetch_all_openai_usage_reports().await;
    active_openai_usage_report(&reports)
        .cloned()
        .or_else(|| reports.into_iter().next())
}

pub(super) async fn fetch_openai_usage_for_account(
    display_name: String,
    mut creds: auth::codex::CodexCredentials,
    account_label: Option<&str>,
) -> ProviderUsage {
    let generation = openai_usage_generation();
    let is_chatgpt = !creds.refresh_token.is_empty() || creds.id_token.is_some();
    if creds.access_token.is_empty() || !is_chatgpt {
        return ProviderUsage {
            provider_name: display_name,
            error: Some("No OpenAI/Codex OAuth credentials found".to_string()),
            ..Default::default()
        };
    }

    let initial_cache_key = openai_usage_cache_key(&creds.access_token, account_label);
    if let Some(cached) = cached_openai_usage(&initial_cache_key) {
        return provider_report_from_openai_usage_data(display_name, &cached);
    }

    if let Some(expires_at) = creds.expires_at {
        let now = chrono::Utc::now().timestamp_millis();
        if expires_at < now + 300_000 && !creds.refresh_token.is_empty() {
            let refreshed = match account_label {
                Some(label) => {
                    crate::auth::oauth::refresh_openai_tokens_for_account(
                        &creds.refresh_token,
                        label,
                    )
                    .await
                }
                None => crate::auth::oauth::refresh_openai_tokens(&creds.refresh_token).await,
            };
            match refreshed {
                Ok(refreshed) => {
                    creds.access_token = refreshed.access_token;
                    creds.refresh_token = refreshed.refresh_token;
                    creds.id_token = refreshed.id_token.or(creds.id_token);
                    creds.account_id = creds.account_id.clone().or_else(|| {
                        creds
                            .id_token
                            .as_deref()
                            .and_then(auth::codex::extract_account_id)
                    });
                    creds.expires_at = Some(refreshed.expires_at);
                }
                Err(e) => {
                    let report = ProviderUsage {
                        provider_name: display_name,
                        error: Some(format!(
                            "Token refresh failed: {} - use `/login openai` to re-authenticate",
                            e
                        )),
                        ..Default::default()
                    };
                    store_openai_usage_for_generation(
                        generation,
                        initial_cache_key,
                        openai_usage_data_from_provider_report(&report),
                    );
                    return report;
                }
            }
        }
    }

    let cache_key = openai_usage_cache_key(&creds.access_token, account_label);
    if cache_key != initial_cache_key
        && let Some(cached) = cached_openai_usage(&cache_key)
    {
        return provider_report_from_openai_usage_data(display_name, &cached);
    }

    let Some(usage_url) = super::openai_usage_url() else {
        return ProviderUsage {
            provider_name: display_name,
            error: Some("Usage endpoint unavailable in unit tests".to_string()),
            ..Default::default()
        };
    };
    let probe_started = super::recovery::begin_probe();
    let client = crate::provider::shared_http_client();
    let request = || {
        let mut builder = client
            .get(&usage_url)
            .header("Accept", "application/json")
            .header("Authorization", format!("Bearer {}", creds.access_token));
        if let Some(ref account_id) = creds.account_id {
            builder = builder.header("chatgpt-account-id", account_id);
        }
        builder
    };

    // Flaky networks (captive portals, wifi roaming) drop single requests.
    // Retry transport failures briefly before reporting usage as unavailable.
    let mut sent = request().send().await;
    for delay_ms in TRANSIENT_RETRY_DELAYS_MS {
        match &sent {
            Err(e) if is_transient_transport_error(e) => {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                sent = request().send().await;
            }
            _ => break,
        }
    }

    let response = match sent {
        Ok(response) => response,
        Err(e) => {
            // Keep showing recent real limits through a network blip. The
            // stale entry is left in place so the next poll retries promptly.
            if let Some(last_good) = recent_good_openai_usage(&cache_key) {
                crate::logging::info(&format!(
                    "OpenAI usage fetch transport error, keeping last-good snapshot: {e}"
                ));
                return provider_report_from_openai_usage_data(display_name, &last_good);
            }
            let report = ProviderUsage {
                provider_name: display_name,
                error: Some(format!("{TRANSPORT_ERROR_PREFIX}{}", e)),
                ..Default::default()
            };
            store_openai_usage_for_generation(
                generation,
                cache_key,
                openai_usage_data_from_provider_report(&report),
            );
            return report;
        }
    };

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let report = ProviderUsage {
            provider_name: display_name,
            error: Some(format!("API error ({}): {}", status, body)),
            ..Default::default()
        };
        store_openai_usage_for_generation(
            generation,
            cache_key,
            openai_usage_data_from_provider_report(&report),
        );
        return report;
    }

    let body_text = match response.text().await {
        Ok(text) => text,
        Err(e) => {
            let report = ProviderUsage {
                provider_name: display_name,
                error: Some(format!("Failed to read response: {}", e)),
                ..Default::default()
            };
            store_openai_usage_for_generation(
                generation,
                cache_key,
                openai_usage_data_from_provider_report(&report),
            );
            return report;
        }
    };

    let json: serde_json::Value = match serde_json::from_str(&body_text) {
        Ok(value) => value,
        Err(e) => {
            let report = ProviderUsage {
                provider_name: display_name,
                error: Some(format!("Failed to parse response: {}", e)),
                ..Default::default()
            };
            store_openai_usage_for_generation(
                generation,
                cache_key,
                openai_usage_data_from_provider_report(&report),
            );
            return report;
        }
    };

    let parsed = parse_openai_usage_payload(&json);

    if let Some(label) = account_label
        && generation == openai_usage_generation()
        && (parsed.hard_limit_reached || !parsed.limits.is_empty())
        && !super::display::usage_reset_passed(
            parsed.limits.iter().map(|limit| limit.resets_at.as_deref()),
        )
    {
        let has_headroom = !parsed.hard_limit_reached
            && parsed.limits.iter().all(|limit| {
                limit.usage_percent.is_finite() && (0.0..99.0).contains(&limit.usage_percent)
            });
        super::recovery::record_probe_outcome("openai", label, probe_started, has_headroom);
    }

    // Read-only detail lookup. Failure must not hide otherwise valid usage.
    let available_expirations = if parsed.available_reset_count.is_some_and(|count| count > 0) {
        super::openai_reset::fetch_available_expirations(&client, &creds)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let report = ProviderUsage {
        provider_name: display_name,
        limits: parsed.limits,
        extra_info: parsed.extra_info,
        hard_limit_reached: parsed.hard_limit_reached,
        openai_credits: parsed.credits,
        openai_reset_credits: parsed.available_reset_count.map(|available_count| {
            jcode_usage_types::OpenAiResetCredits {
                available_count,
                available_expirations,
                account_label: account_label.map(str::to_string),
                ordinary_usage_allowed: parsed.ordinary_usage_allowed,
            }
        }),
        anthropic_limit_reset: None,
        error: None,
        oauth_source_key: None,
        last_used_unix_secs: None,
    };
    store_openai_usage_for_generation(
        generation,
        cache_key,
        openai_usage_data_from_provider_report(&report),
    );
    report
}

pub(super) fn active_openai_usage_report(results: &[ProviderUsage]) -> Option<&ProviderUsage> {
    let accounts = auth::codex::list_accounts().unwrap_or_default();
    if accounts.is_empty() {
        return results
            .iter()
            .find(|report| match report.oauth_source_key.as_deref() {
                Some(key) => key == "openai:oauth:default",
                None => report.provider_name.starts_with("OpenAI (ChatGPT)"),
            });
    }

    let active_label = auth::codex::active_account_label();
    let account = active_label
        .as_deref()
        .and_then(|label| accounts.iter().find(|account| account.label == label))
        .or_else(|| accounts.first())?;
    let key = format!("openai:oauth:{}", account.label);
    let expected_name =
        openai_provider_display_name(account.email.as_deref(), accounts.len(), accounts.len() > 1);
    results
        .iter()
        .find(|report| report.oauth_source_key.as_deref() == Some(&key))
        // Direct account probes do not go through the aggregate source tagger.
        .or_else(|| {
            results.iter().find(|report| {
                report.oauth_source_key.is_none() && report.provider_name == expected_name
            })
        })
}
