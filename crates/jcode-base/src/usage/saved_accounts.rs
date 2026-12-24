// Purpose: Fetch a selected saved login and expose label and email caches plus recovery polling.
// Invariants: Never change the active login and require unique email attribution before reuse.
// Outbound module/file tree:
// crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
use super::*;

/// Fetch a saved login's subscription limits without selecting it as active.
/// Identity is explicit rather than inferred from a provider display name.
pub async fn fetch_saved_account_usage(provider: &str, label: &str) -> ProviderUsage {
    let result = match provider {
        "claude" | "anthropic" => match auth::claude::list_accounts() {
            Ok(accounts) => match accounts.into_iter().find(|account| account.label == label) {
                Some(account) => {
                    return fetch_anthropic_usage_for_token(
                        format!("Claude {label}"),
                        account.access,
                        account.refresh,
                        account.label,
                        account.expires,
                    )
                    .await;
                }
                None => "Saved Claude account no longer exists".to_string(),
            },
            Err(error) => error.to_string(),
        },
        "openai" => match auth::codex::load_credentials_for_account(label) {
            Ok(credentials) => {
                let report = fetch_openai_usage_for_account(
                    format!("OpenAI {label}"),
                    credentials,
                    Some(label),
                )
                .await;
                // Direct probes skip the aggregate fetch, so project activity here.
                let mut report = sourced(report, format!("openai:oauth:{label}"));
                local_activity::Snapshot::read().attach(&mut report);
                return report;
            }
            Err(error) => error.to_string(),
        },
        _ => "Subscription usage is unsupported for this provider".to_string(),
    };
    ProviderUsage {
        provider_name: format!("{provider} {label}"),
        error: Some(result),
        ..Default::default()
    }
}

pub async fn refresh_usage_limit_recovery(provider: &str, label: &str) {
    if provider == "claude-code" {
        super::claude_code::refresh_recovery(label).await;
    } else {
        if tokio::time::timeout(
            std::time::Duration::from_secs(20),
            super::fetch_saved_account_usage(provider, label),
        )
        .await
        .is_err()
        {
            crate::logging::debug("Usage recovery probe timed out");
        }
    }
}

static OPENAI_LABEL_REFRESH_IN_FLIGHT: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashSet<String>>,
> = std::sync::OnceLock::new();

/// Usage for one saved OpenAI account, by label. Never blocks: reads the
/// label-scoped cache and, when stale, refreshes that account in the
/// background. Use this for the account a request actually authenticates
/// as, not `get_openai_usage_sync`, which follows the global active login.
pub fn get_openai_usage_for_label_sync(label: &str) -> OpenAIUsageData {
    let label = label.trim().to_string();
    if label.is_empty() {
        return OpenAIUsageData::default();
    }
    let key = openai_usage_cache_key("", Some(&label));
    let snapshot = match openai_usage_cache().try_lock() {
        Ok(map) => map.get(&key).cloned(),
        Err(_) => None,
    };
    let stale = snapshot.as_ref().is_none_or(OpenAIUsageData::is_stale);
    if stale && let Ok(runtime) = tokio::runtime::Handle::try_current() {
        let in_flight = OPENAI_LABEL_REFRESH_IN_FLIGHT.get_or_init(Default::default);
        if in_flight
            .lock()
            .is_ok_and(|mut labels| labels.insert(label.clone()))
        {
            runtime.spawn(async move {
                if let Ok(accounts) = auth::codex::list_accounts()
                    && let Some(account) =
                        accounts.into_iter().find(|account| account.label == label)
                {
                    let creds = auth::codex::CodexCredentials {
                        access_token: account.access_token,
                        refresh_token: account.refresh_token,
                        id_token: account.id_token,
                        account_id: account.account_id,
                        expires_at: account.expires_at,
                    };
                    fetch_openai_usage_for_account("OpenAI (ChatGPT)".into(), creds, Some(&label))
                        .await;
                }
                if let Ok(mut labels) = in_flight.lock() {
                    labels.remove(&label);
                }
            });
        }
    }
    snapshot.map_or_else(OpenAIUsageData::default, |data| data.display_snapshot())
}

/// Read the session's saved Anthropic login and warm a missing cache off-thread.
pub fn get_anthropic_usage_for_label_sync(label: &str) -> Option<AccountUsageSnapshot> {
    let label = label.trim();
    if label.is_empty() {
        return None;
    }
    let snapshot = cached_account_usage_status_snapshot(MultiAccountProviderKind::Anthropic, label);
    if snapshot.is_none()
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        static ATTEMPTS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Instant>>> =
            std::sync::OnceLock::new();
        let attempts = ATTEMPTS.get_or_init(Default::default);
        let refresh = attempts.try_lock().is_ok_and(|mut attempts| {
            attempts.retain(|_, started| started.elapsed() < CACHE_DURATION);
            if attempts.contains_key(label) {
                return false;
            }
            attempts.insert(label.to_string(), Instant::now());
            true
        });
        if refresh {
            let label = label.to_string();
            runtime.spawn(async move {
                fetch_saved_account_usage("claude", &label).await;
            });
        }
    }
    snapshot
}

#[derive(Default)]
struct EmailScopedOpenAiUsage {
    generation: u64,
    data: OpenAIUsageData,
    refreshing: bool,
}

impl EmailScopedOpenAiUsage {
    fn current(&mut self, generation: u64) -> &mut Self {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Default::default()
            };
        }
        self
    }
}

static OPENAI_EMAIL_USAGE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<String, EmailScopedOpenAiUsage>>,
> = std::sync::OnceLock::new();

fn normalized_usage_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn unique_openai_account_for_email<'a>(
    accounts: &'a [auth::codex::OpenAiAccount],
    email: &str,
) -> Option<&'a auth::codex::OpenAiAccount> {
    let email = normalized_usage_email(email);
    if email.is_empty() {
        return None;
    }
    let mut matches = accounts.iter().filter(|account| {
        account
            .email
            .as_deref()
            .is_some_and(|candidate| normalized_usage_email(candidate) == email)
    });
    let account = matches.next()?;
    // An email may identify multiple workspace logins with different quotas.
    matches.next().is_none().then_some(account)
}

async fn fetch_openai_usage_for_email(email: &str) -> OpenAIUsageData {
    let accounts = auth::codex::list_accounts();
    let Some(account) = unique_openai_account_for_email(accounts.as_deref().unwrap_or(&[]), email)
    else {
        return OpenAIUsageData {
            fetched_at: Some(Instant::now()),
            last_error: Some("No unique OpenAI OAuth account matches this email".into()),
            ..Default::default()
        };
    };
    let credentials = auth::codex::CodexCredentials {
        access_token: account.access_token.clone(),
        refresh_token: account.refresh_token.clone(),
        id_token: account.id_token.clone(),
        account_id: account.account_id.clone(),
        expires_at: account.expires_at,
    };
    let report = fetch_openai_usage_for_account(
        "OpenAI (ChatGPT)".into(),
        credentials,
        Some(&account.label),
    )
    .await;
    openai_usage_data_from_provider_report(&report)
}

/// Nonblocking usage for the session's OAuth email, never the global login.
///
/// Reads only an in-memory, normalized exact-email cache on the render thread.
/// Account lookup and refresh run in the background and reuse the label-scoped
/// usage cache. Unknown or ambiguous emails return unavailable data. With no
/// runtime, cached data is still readable but no refresh is started.
pub fn get_openai_usage_for_email_sync(email: &str) -> OpenAIUsageData {
    let email = normalized_usage_email(email);
    if email.is_empty() {
        return OpenAIUsageData::default();
    }
    let cache = OPENAI_EMAIL_USAGE.get_or_init(Default::default);
    let Ok(mut entries) = cache.try_lock() else {
        return OpenAIUsageData::default();
    };
    let generation = openai_usage_generation();
    let entry = entries
        .entry(email.clone())
        .or_default()
        .current(generation);
    let snapshot = entry.data.display_snapshot();
    if !entry.refreshing
        && entry.data.is_stale()
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        entry.refreshing = true;
        runtime.spawn(async move {
            let data = fetch_openai_usage_for_email(&email).await;
            if let Ok(mut entries) = cache.lock()
                && generation == openai_usage_generation()
                && let Some(entry) = entries.get_mut(&email)
                && entry.generation == generation
            {
                entry.data = data;
                entry.refreshing = false;
            }
        });
    }
    snapshot
}

#[cfg(test)]
mod email_usage_tests {
    use super::*;

    fn account(label: &str, email: Option<&str>) -> auth::codex::OpenAiAccount {
        auth::codex::OpenAiAccount {
            record_id: None,
            label: label.into(),
            email: email.map(str::to_string),
            access_token: String::new(),
            refresh_token: String::new(),
            id_token: None,
            account_id: None,
            expires_at: None,
        }
    }

    fn usage(ratio: f32) -> OpenAIUsageData {
        OpenAIUsageData {
            five_hour: Some(OpenAIUsageWindow {
                name: "5-hour window".into(),
                usage_ratio: ratio,
                resets_at: None,
            }),
            fetched_at: Some(Instant::now()),
            ..Default::default()
        }
    }

    #[test]
    fn email_resolution_is_exact_normalized_and_not_first_account() {
        let accounts = vec![
            account("global", Some("global@example.test")),
            account("session", Some(" Session@Example.Test ")),
            account("unknown-profile", None),
        ];
        assert_eq!(
            unique_openai_account_for_email(&accounts, " session@EXAMPLE.test ")
                .map(|account| account.label.as_str()),
            Some("session")
        );
        for email in ["", " ", "missing@example.test", "example.test", "session"] {
            assert!(unique_openai_account_for_email(&accounts, email).is_none());
        }
    }

    #[test]
    fn email_resolution_rejects_multiple_workspace_accounts() {
        let accounts = vec![
            account("personal", Some("shared@example.test")),
            account("workspace", Some("SHARED@example.test")),
        ];
        assert!(unique_openai_account_for_email(&accounts, "shared@example.test").is_none());
    }

    #[test]
    fn email_cache_keeps_account_snapshots_separate() {
        let mut entries = HashMap::<String, EmailScopedOpenAiUsage>::new();
        for (email, ratio) in [("healthy@example.test", 0.18), ("full@example.test", 1.0)] {
            entries.insert(
                normalized_usage_email(email),
                EmailScopedOpenAiUsage {
                    generation: 7,
                    data: usage(ratio),
                    refreshing: false,
                },
            );
        }
        let healthy = entries
            .get_mut(&normalized_usage_email(" HEALTHY@example.test "))
            .unwrap()
            .current(7)
            .data
            .display_snapshot();
        assert_eq!(healthy.five_hour.unwrap().usage_ratio, 0.18);
        let full = entries
            .get_mut("full@example.test")
            .unwrap()
            .current(7)
            .data
            .display_snapshot();
        assert!(full.exhausted());
        let unknown = entries
            .entry("unknown@example.test".into())
            .or_default()
            .current(7);
        assert!(!unknown.data.has_limits());
        assert!(unknown.data.is_stale());
    }

    #[test]
    fn email_cache_generation_change_discards_snapshot_and_inflight_marker() {
        let mut entry = EmailScopedOpenAiUsage {
            generation: 7,
            data: usage(1.0),
            refreshing: true,
        };
        assert!(entry.current(7).data.exhausted());
        let invalidated = entry.current(8);
        assert!(!invalidated.data.has_limits());
        assert!(invalidated.data.is_stale());
        assert!(!invalidated.refreshing);
        assert_eq!(invalidated.generation, 8);
    }

    #[test]
    fn email_accessor_without_runtime_is_unavailable_for_unknown_identity() {
        assert!(!get_openai_usage_for_email_sync("").has_limits());
        assert!(!get_openai_usage_for_email_sync("unknown-accessor@example.test").has_limits());
    }
}
