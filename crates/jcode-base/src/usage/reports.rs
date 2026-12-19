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
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-base/src/usage/tests/windows.rs
// └── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
use super::*;

/// Fetch usage from all connected providers with OAuth credentials.
/// Returns a list of ProviderUsage, one per provider that has credentials.
/// Results are cached for 2 minutes to avoid hitting rate limits.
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
    let cache = PROVIDER_USAGE_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let openai_generation = openai_usage_generation();

    let now = Instant::now();
    let mut cached_results = if let Ok(map) = cache.lock() {
        map.values().map(|(_, r)| r.clone()).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    local_activity::refresh_cached_oauth_activity(&mut cached_results);
    sort_reports_most_recent_first(&mut cached_results);
    let all_fresh = if let Ok(map) = cache.lock() {
        !map.is_empty()
            && map
                .values()
                .all(|(fetched_at, report)| provider_usage_cache_is_fresh(now, *fetched_at, report))
    } else {
        false
    };

    accessors::current_anthropic_usage_key();
    if all_fresh && anthropic_generation == credential_keys::anthropic_usage_generation() {
        on_update(ProviderUsageProgress {
            completed: cached_results.len(),
            total: cached_results.len(),
            done: true,
            from_cache: true,
            results: cached_results.clone(),
        });
        return cached_results;
    }

    let mut results = cached_results.clone();
    if !cached_results.is_empty() {
        on_update(ProviderUsageProgress {
            results: cached_results,
            completed: 0,
            total: 0,
            done: false,
            from_cache: true,
        });
    }

    let mut tasks = tokio::task::JoinSet::<Option<ProviderUsage>>::new();
    let (mut total, mut anthropic_key) =
        enqueue_with_stable_anthropic_key(|| enqueue_provider_usage_tasks(&mut tasks));

    if total == 0 {
        sync_cached_usage_from_reports(
            &results,
            anthropic_key.as_deref(),
            anthropic_generation,
            openai_generation,
        )
        .await;
        if let Ok(mut map) = cache.lock() {
            map.clear();
        }
        on_update(ProviderUsageProgress {
            results: results.clone(),
            completed: 0,
            total: 0,
            done: true,
            from_cache: false,
        });
        return results;
    }

    let mut completed = 0usize;
    for attempt in 0..2 {
        while let Some(joined) = tasks.join_next().await {
            completed += 1;
            accessors::current_anthropic_usage_key();
            let current = anthropic_generation == credential_keys::anthropic_usage_generation();
            if !current {
                results.retain(|report| !is_anthropic_oauth_report(report));
            }
            if let Ok(Some(report)) = joined
                && (current || !is_anthropic_oauth_report(&report))
            {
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
        sync_cached_usage_from_reports(
            &results,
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
        if attempt == 1 {
            upsert_provider_usage(
                &mut results,
                ProviderUsage {
                    provider_name: "Anthropic".into(),
                    error: Some(
                        "Claude credentials changed again while fetching usage; retry /usage."
                            .into(),
                    ),
                    ..Default::default()
                },
            );
            break;
        }
        // A verified rotation changes token identity too; retry only Claude, once.
        anthropic_generation = current;
        let (added, key) =
            enqueue_with_stable_anthropic_key(|| enqueue_anthropic_usage_tasks(&mut tasks));
        total += added;
        anthropic_key = key;
    }

    if let Ok(mut map) = cache.lock()
        && openai_generation == openai_usage_generation()
        && anthropic_generation == credential_keys::anthropic_usage_generation()
    {
        map.clear();
        let now = Instant::now();
        for r in &results {
            map.insert(report_key(r).to_owned(), (now, r.clone()));
        }
    }

    on_update(ProviderUsageProgress {
        results: results.clone(),
        completed: total,
        total,
        done: true,
        from_cache: false,
    });

    results
}

fn report_key(report: &ProviderUsage) -> &str {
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
    });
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
    let mut anthropic_reports = results
        .iter()
        .filter(|report| report.provider_name.starts_with("Anthropic"));

    let first = anthropic_reports.next()?;
    if !first.provider_name.contains(" - ") {
        return Some(first);
    }

    results
        .iter()
        .find(|report| {
            report.provider_name.starts_with("Anthropic") && report.provider_name.contains(" ✦")
        })
        .or(Some(first))
}
