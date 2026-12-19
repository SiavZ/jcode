// Purpose: Queue provider-specific usage jobs and sweep uncovered activity sources.
// Invariants: Check Claude identity across enqueueing and avoid scheduling duplicate ledger reports.
// Outbound module/file tree:
// crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/antigravity.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/reports.rs
// └── crates/jcode-base/src/usage/tests/accounts.rs
use super::*;

/// Enqueue the usage fetches and return the Claude usage key they belong to.
///
/// The key is read before and after enqueueing. The tasks pick the active
/// Claude account while they are enqueued, so if the active login changed in
/// between, the active report cannot be tied to one account. Then no key is
/// returned and the Claude report is neither cached nor applied, which is
/// better than storing one account's usage under another account's key.
pub(super) fn enqueue_with_stable_anthropic_key(
    enqueue: impl FnOnce() -> usize,
) -> (usize, Option<String>) {
    let before = accessors::current_anthropic_usage_key();
    let generation = credential_keys::anthropic_usage_generation();
    let total = enqueue();
    let after = accessors::current_anthropic_usage_key();
    let key = before.filter(|key| {
        after.as_ref() == Some(key) && generation == credential_keys::anthropic_usage_generation()
    });
    (total, key)
}

pub(super) fn enqueue_provider_usage_tasks(
    tasks: &mut tokio::task::JoinSet<Option<ProviderUsage>>,
) -> usize {
    let mut total = 0usize;

    total += enqueue_anthropic_usage_tasks(tasks);
    total += enqueue_openai_usage_tasks(tasks);
    total += enqueue_api_key_usage_tasks(tasks);
    total += claude_code::enqueue_claude_code_usage_tasks(tasks);

    if openrouter_api_key().is_some() {
        tasks.spawn(async {
            fetch_openrouter_usage_report().await.map(|mut report| {
                attach_activity(&mut report, "openrouter");
                report
            })
        });
        total += 1;
    }

    if auth::copilot::has_copilot_credentials() {
        tasks.spawn(async {
            fetch_copilot_usage_report().await.map(|mut report| {
                attach_activity(&mut report, "copilot");
                report
            })
        });
        total += 1;
    }

    total += antigravity::enqueue(tasks);

    if auth::gemini::has_api_key() {
        tasks.spawn(async {
            fetch_gemini_usage_report().await.map(|mut report| {
                attach_activity(&mut report, "gemini");
                report
            })
        });
        total += 1;
    }

    if auth::cursor::has_cursor_native_auth() {
        tasks.spawn(async {
            fetch_cursor_usage_report().await.map(|mut report| {
                attach_activity(&mut report, "cursor");
                report
            })
        });
        total += 1;
    }

    if crate::subscription_catalog::configured_api_key().is_some() {
        tasks.spawn(async {
            fetch_jcode_usage_report().await.map(|mut report| {
                attach_activity(&mut report, "jcode");
                report
            })
        });
        total += 1;
    }

    total += enqueue_activity_sweeper_task(tasks);

    total
}

/// Source-key prefixes that already get a dedicated `/usage` report; the
/// sweeper skips these so used-but-unreported logins (Cursor, Bedrock,
/// Azure, jcode subscription, ...) still show recency + local spend without
/// double-listing covered providers.
pub(super) fn activity_source_has_dedicated_report(source_key: &str) -> bool {
    // Dual-auth and OAuth surfaces always reported above.
    if source_key.starts_with("claude:") || source_key.starts_with("openai:") {
        return true;
    }
    // Claude Code instances get a probe report while the CLI is installed.
    if source_key == "claude-code" || source_key.starts_with("claude-code:") {
        return crate::auth::claude_code::binary_available();
    }
    match source_key {
        "openrouter" => openrouter_api_key().is_some(),
        "copilot" => auth::copilot::has_copilot_credentials(),
        "antigravity" => auth::antigravity::official_cli_available(),
        "gemini" => auth::gemini::has_api_key(),
        "cursor" => auth::cursor::has_cursor_native_auth(),
        "jcode" => crate::subscription_catalog::configured_api_key().is_some(),
        _ => {
            // The native Muse subscription stores its credential outside the env
            // files, so it needs its own check; without it the subscription is
            // reported twice and the generic entry wins with an empty snapshot.
            if source_key == format!("openai-compatible:{}", crate::auth::muse::PROFILE_ID) {
                return crate::auth::muse::has_cached_auth();
            }
            // Direct OpenAI-compatible profiles are reported by the API-key
            // module whenever their key is configured.
            source_key
                .strip_prefix("openai-compatible:")
                .and_then(crate::provider_catalog::openai_compatible_profile_by_id)
                .map(|profile| {
                    crate::provider_catalog::load_api_key_from_env_or_config(
                        profile.api_key_env,
                        profile.env_file,
                    )
                    .is_some()
                })
                .unwrap_or(false)
        }
    }
}

/// One catch-all task that reports every ledger entry without a dedicated
/// fetcher: last-used recency plus locally tracked spend.
fn enqueue_activity_sweeper_task(tasks: &mut tokio::task::JoinSet<Option<ProviderUsage>>) -> usize {
    let leftover: Vec<(String, crate::provider_activity::ProviderActivityEntry)> =
        crate::provider_activity::all_entries()
            .into_iter()
            .filter(|(key, _)| !activity_source_has_dedicated_report(key))
            .collect();
    if leftover.is_empty() {
        return 0;
    }

    let count = leftover.len();
    for (source_key, entry) in leftover {
        tasks.spawn(async move {
            let mut extra_info = Vec::new();
            if source_key == "jcode" {
                extra_info.push((
                    "Inference balance".to_string(),
                    "Unavailable: no Jcode account credential configured. Use /login jcode to load your remaining allowance.".to_string(),
                ));
            }
            if let Some(spend) = entry.spend {
                extra_info.push((
                    "Local spend (this machine)".to_string(),
                    format!(
                        "${:.2} today · ${:.2} this month · ${:.2} all-time",
                        spend.day_usd, spend.month_usd, spend.all_time_usd
                    ),
                ));
            }
            let mut report = ProviderUsage {
                provider_name: crate::provider_activity::display_name_for_source_key(&source_key),
                extra_info,
                ..Default::default()
            };
            attach_activity(&mut report, &source_key);
            Some(report)
        });
    }
    count
}

pub(super) fn enqueue_anthropic_usage_tasks(
    tasks: &mut tokio::task::JoinSet<Option<ProviderUsage>>,
) -> usize {
    let accounts = match auth::claude::list_accounts_with_refresh_sources() {
        Ok(a) if !a.is_empty() => a,
        _ => match auth::claude::load_credentials_with_source() {
            Ok((creds, source)) if !creds.access_token.is_empty() => {
                tasks.spawn(async move {
                    let mut report = fetch_anthropic_usage_for_source(
                        "Anthropic (Claude)".to_string(),
                        creds,
                        None,
                        source,
                    )
                    .await;
                    attach_activity(&mut report, "claude:oauth:default");
                    Some(report)
                });
                return 1;
            }
            _ => return 0,
        },
    };

    let active_label = auth::claude::active_account_label();
    let account_count = accounts.len();
    for (account, source) in accounts {
        let label = if account_count > 1 {
            let active_marker = if active_label.as_deref() == Some(&account.label) {
                " ✦"
            } else {
                ""
            };
            let name = auth::account_store::masked_account_name(account.email.as_deref());
            format!("Anthropic - {name}{active_marker}")
        } else {
            let email_suffix = account
                .email
                .as_deref()
                .map(mask_email)
                .map_or_else(String::new, |m| format!(" ({})", m));
            format!("Anthropic (Claude){}", email_suffix)
        };

        tasks.spawn(async move {
            let source_key = format!("claude:oauth:{}", account.label);
            let mut report = fetch_anthropic_usage_for_source(
                label,
                auth::claude::ClaudeCredentials {
                    access_token: account.access,
                    refresh_token: account.refresh,
                    expires_at: account.expires,
                    scopes: account.scopes,
                    subscription_type: account.subscription_type,
                },
                Some(account.label),
                source,
            )
            .await;
            attach_activity(&mut report, &source_key);
            Some(report)
        });
    }

    account_count
}

fn enqueue_openai_usage_tasks(tasks: &mut tokio::task::JoinSet<Option<ProviderUsage>>) -> usize {
    if let Ok(accounts) = auth::codex::list_accounts()
        && !accounts.is_empty()
    {
        let active_label = auth::codex::active_account_label();
        let account_count = accounts.len();
        for account in accounts {
            let display_name = openai_provider_display_name(
                account.email.as_deref(),
                account_count,
                active_label.as_deref() == Some(&account.label),
            );
            let account_label = account.label;
            let creds = auth::codex::CodexCredentials {
                access_token: account.access_token,
                refresh_token: account.refresh_token,
                id_token: account.id_token,
                account_id: account.account_id,
                expires_at: account.expires_at,
            };
            tasks.spawn(async move {
                let source_key = format!("openai:oauth:{}", account_label);
                let mut report =
                    fetch_openai_usage_for_account(display_name, creds, Some(&account_label)).await;
                attach_activity(&mut report, &source_key);
                Some(report)
            });
        }
        return account_count;
    }

    let creds = match auth::codex::load_credentials() {
        Ok(creds) => creds,
        Err(_) => return 0,
    };
    let is_chatgpt = !creds.refresh_token.is_empty() || creds.id_token.is_some();
    if !is_chatgpt || creds.access_token.is_empty() {
        return 0;
    }

    tasks.spawn(async move {
        let mut report = fetch_openai_usage_for_account(
            openai_provider_display_name(None, 1, true),
            creds,
            None,
        )
        .await;
        attach_activity(&mut report, "openai:oauth:default");
        Some(report)
    });
    1
}
