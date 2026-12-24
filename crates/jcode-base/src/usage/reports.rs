// Purpose: Stream cached and refreshed provider reports and synchronize active quota views.
// Invariants: Recheck credential generations before publication and key duplicate display names by OAuth source.
// Outbound module/file tree:
// crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-base/src/usage/tests/windows.rs
// └── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
use super::*;

/// Fetch subscription limits and API-key activity. Remote probes are cached
/// to avoid hitting rate limits, but local spend and recency are always live.
pub async fn fetch_all_provider_usage() -> Vec<ProviderUsage> {
    fetch_all_provider_usage_progressive(|_| {}).await
}

/// Fetch usage from all connected providers and report incremental progress as
/// each provider/account finishes. Cached data is emitted immediately when
/// available so the UI can show useful stale/fresh context while live refreshes
/// are still in flight.
pub async fn fetch_all_provider_usage_progressive<F>(mut on_update: F) -> Vec<ProviderUsage>
where
    F: FnMut(ProviderUsageProgress) + Send,
{
    accessors::current_anthropic_usage_key();
    let mut anthropic_generation = credential_keys::anthropic_usage_generation();
    let home = provider_cache_home();
    let openai_generation = openai_usage_generation();
    let (mut results, all_fresh) = cached_provider_reports(home.as_deref());
    let activity = local_activity::Snapshot::read();
    if !results.is_empty() {
        activity.refresh(&mut results);
    }

    accessors::current_anthropic_usage_key();
    if all_fresh && anthropic_generation == credential_keys::anthropic_usage_generation() {
        on_update(ProviderUsageProgress {
            completed: results.len(),
            total: results.len(),
            done: true,
            from_cache: true,
            results: results.clone(),
        });
        return results;
    }

    if !results.is_empty() {
        on_update(ProviderUsageProgress {
            results: results.clone(),
            completed: 0,
            total: 0,
            done: false,
            from_cache: true,
        });
    }

    let mut tasks = tokio::task::JoinSet::<Option<ProviderUsage>>::new();
    let (mut total, mut anthropic_key) =
        enqueue_with_stable_anthropic_key(|| enqueue_provider_usage_tasks(&mut tasks, &activity));
    // Stale or ledger-only cards are useful while loading but must not become
    // fresh quota reports if their credential disappeared or a probe failed.
    let mut fetched = HashMap::new();

    let mut completed = 0usize;
    for attempt in 0..2 {
        while let Some(joined) = tasks.join_next().await {
            completed += 1;
            accessors::current_anthropic_usage_key();
            let current = anthropic_generation == credential_keys::anthropic_usage_generation();
            if !current {
                results.retain(|report| !is_anthropic_oauth_report(report));
                fetched.retain(|_, report| !is_anthropic_oauth_report(report));
            }
            if let Ok(Some(mut report)) = joined
                && (current || !is_anthropic_oauth_report(&report))
            {
                fetched.insert(report_key(&report).to_owned(), report.clone());
                activity.attach(&mut report);
                upsert_provider_usage(&mut results, report);
            }

            on_update(ProviderUsageProgress {
                results: results.clone(),
                completed,
                total,
                done: false,
                from_cache: false,
            });
        }
        let reports: Vec<_> = fetched.values().cloned().collect();
        sync_cached_usage_from_reports(
            &reports,
            anthropic_key.as_deref(),
            anthropic_generation,
            openai_generation,
        )
        .await;
        accessors::current_anthropic_usage_key();
        let current = credential_keys::anthropic_usage_generation();
        if anthropic_generation == current {
            break;
        }
        results.retain(|report| !is_anthropic_oauth_report(report));
        fetched.retain(|_, report| !is_anthropic_oauth_report(report));
        if attempt == 1 {
            let report = ProviderUsage {
                provider_name: "Anthropic".into(),
                error: Some(
                    "Claude credentials changed again while fetching usage; retry /usage.".into(),
                ),
                ..Default::default()
            };
            fetched.insert(report_key(&report).to_owned(), report.clone());
            upsert_provider_usage(&mut results, report);
            break;
        }
        // A verified rotation changes token identity too; retry only Claude, once.
        anthropic_generation = current;
        let (added, key) =
            enqueue_with_stable_anthropic_key(|| enqueue_anthropic_usage_tasks(&mut tasks));
        total += added;
        anthropic_key = key;
    }

    let reports: Vec<_> = fetched.into_values().collect();
    let mut results = reports.clone();
    if let Some(home) = home
        && provider_cache_home().as_ref() == Some(&home)
        && let Ok(mut cache) = PROVIDER_USAGE_CACHE.lock()
        && openai_generation == openai_usage_generation()
        && anthropic_generation == credential_keys::anthropic_usage_generation()
    {
        *cache = Some(ProviderUsageCache {
            home,
            fetched_at: Instant::now(),
            reports,
        });
    }
    // A completion can arrive while the remote probes are still outstanding.
    local_activity::Snapshot::read().refresh(&mut results);

    on_update(ProviderUsageProgress {
        results: results.clone(),
        completed: total,
        total,
        done: true,
        from_cache: false,
    });

    results
}

pub(super) fn report_key(report: &ProviderUsage) -> &str {
    report
        .oauth_source_key
        .as_deref()
        .unwrap_or(&report.provider_name)
}

pub(super) fn upsert_provider_usage(results: &mut Vec<ProviderUsage>, report: ProviderUsage) {
    if let Some(existing) = results
        .iter_mut()
        .find(|existing| report_key(existing) == report_key(&report))
    {
        *existing = report;
    } else {
        results.push(report);
    }
    sort_reports_most_recent_first(results);
}

/// Order reports so the most recently used login comes first. Sources jcode
/// has never used sort last, alphabetically for stability.
pub(super) fn sort_reports_most_recent_first(results: &mut [ProviderUsage]) {
    results.sort_by(|a, b| {
        b.last_used_unix_secs
            .cmp(&a.last_used_unix_secs)
            .then_with(|| a.provider_name.cmp(&b.provider_name))
            .then_with(|| report_key(a).cmp(report_key(b)))
    });
}

/// The historically named field is the stable activity identity, not an
/// indication that a credential is OAuth. Never infer it from a display name.
pub(super) fn sourced(mut report: ProviderUsage, source_key: impl Into<String>) -> ProviderUsage {
    report.oauth_source_key = Some(source_key.into());
    report
}

fn is_anthropic_oauth_report(report: &ProviderUsage) -> bool {
    report.provider_name == "Anthropic"
        || report.provider_name.starts_with("Anthropic (")
        || report.provider_name.starts_with("Anthropic - ")
}

async fn sync_cached_usage_from_reports(
    results: &[ProviderUsage],
    anthropic_key: Option<&str>,
    anthropic_generation: u64,
    openai_generation: u64,
) {
    publish_active_anthropic_usage_from_cache(anthropic_key, anthropic_generation).await;
    sync_openai_usage_from_reports(results, openai_generation).await;
}

async fn publish_active_anthropic_usage_from_cache(expected_key: Option<&str>, generation: u64) {
    let Some(key) = expected_key else {
        return;
    };
    if accessors::current_anthropic_usage_key().as_deref() != Some(key)
        || generation != credential_keys::anthropic_usage_generation()
    {
        return;
    }
    // Display reports carry no credential proof; only the scoped cache may publish quota.
    let Some(data) = cached_or_shared_anthropic_usage(key) else {
        return;
    };
    let usage = get_usage().await;
    let mut snapshot = usage.write().await;
    if generation != credential_keys::anthropic_usage_generation()
        || !credential_keys::key_is_current(key)
    {
        return;
    }
    *snapshot = ActiveUsage {
        key: Some(key.to_owned()),
        data,
    };
}

#[cfg(test)]
pub(super) async fn sync_active_anthropic_usage_from_reports(
    _results: &[ProviderUsage],
    fetched_for: Option<String>,
) {
    let generation = credential_keys::anthropic_usage_generation();
    publish_active_anthropic_usage_from_cache(fetched_for.as_deref(), generation).await;
}

#[cfg(test)]
pub(crate) async fn sync_openai_usage_reports_for_tests(
    results: &[ProviderUsage],
    generation: u64,
) {
    sync_openai_usage_from_reports(results, generation).await;
}

pub(super) async fn sync_openai_usage_from_reports(results: &[ProviderUsage], generation: u64) {
    let report = active_openai_usage_report(results);
    let usage = get_openai_usage_cell().await;
    let mut cached = usage.write().await;
    if generation != openai_usage_generation() {
        return;
    }

    match report {
        Some(report) => {
            // Exact-label cache storage owns generation-bound quota clearing.
            // Aggregate display synchronization must preserve newer and auth markers.
            *cached = openai_usage_data_from_provider_report(report);
        }
        None => {
            *cached = OpenAIUsageData {
                fetched_at: Some(Instant::now()),
                last_error: Some("No OpenAI/Codex OAuth credentials found".to_string()),
                ..Default::default()
            };
        }
    }
}

#[cfg(test)]
pub(super) fn active_anthropic_usage_report(results: &[ProviderUsage]) -> Option<&ProviderUsage> {
    // An API key can be the most recently used Anthropic credential, but it
    // must never replace the active OAuth account's quota or reset state.
    results
        .iter()
        .filter(|report| match report.oauth_source_key.as_deref() {
            Some(key) => key.starts_with("claude:oauth:"),
            None => {
                report.provider_name.starts_with("Anthropic (Claude)")
                    || report.provider_name.starts_with("Anthropic - ")
            }
        })
        .min_by_key(|report| !report.provider_name.contains(" ✦"))
}
