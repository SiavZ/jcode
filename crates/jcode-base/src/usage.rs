// Purpose: Expose quota tracking, reset operations and account reports with shared polling policy.
// Invariants: Keep test endpoint overrides local to tests and separate provider, transport and error intervals.
// Outbound module/file tree:
// crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/accounts.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/anthropic_fable_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/antigravity.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/banked.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-base/src/usage/startup_snapshot.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage.rs
// ├── crates/jcode-app-core/src/account_slot_tests.rs
// ├── crates/jcode-app-core/src/overnight/preflight.rs
// ├── crates/jcode-app-core/src/server/account_switch.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/account_usage/tests.rs
// ├── crates/jcode-app-core/src/server/client_interrupt.rs
// ├── crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/usage_display.rs
// ├── crates/jcode-app-core/src/usage_tests.rs
// ├── crates/jcode-app-core/src/usage_tests/provider_reports.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude_usage_rotation_tests.rs
// ├── crates/jcode-base/src/auth/oauth/claude_tokens.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/quota_recheck.rs
// ├── crates/jcode-base/src/provider/tests/quota_snapshot.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/account_probes.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/local_activity/tests.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/subscription_cases_1_tests.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_usage.rs
// ├── crates/jcode-tui/src/tui/app/remote_header_hint.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/account_acknowledgements.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_live_identity.rs
// ├── crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-tui/src/tui/backend_tests.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/quota.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/quota_rows.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/usage_status.rs
// ├── src/cli/cloud_move/departure.rs
// ├── src/cli/cloud_move/session_install.rs
// ├── src/cli/commands/report_info/tests.rs
// ├── src/cli/commands/report_info/usage.rs
// └── src/cli/startup/provider_runtimes.rs
//! Subscription usage tracking.
//!
//! Fetches usage information from Anthropic's OAuth usage endpoint and OpenAI's ChatGPT wham/usage endpoint.

use crate::auth;
mod accessors;
mod account_fetch;
pub use account_fetch::fetch_oauth_account_usage;
mod anthropic_fable_reset;
mod anthropic_reset;
pub(crate) use anthropic_fable_reset::auto_reset_fable_usage;
mod anthropic_response;
pub use anthropic_response::record_anthropic_response_limits;
pub(crate) use credential_keys::invalidate_auth_failure as invalidate_anthropic_usage_auth_failure;
mod antigravity;
mod api_keys;
mod banked;
pub use banked::{AccountBankedResets, cached_account_banked_resets};
mod cache;
mod claude_code;
mod disk_cache;
mod display;
mod flight;
mod local_activity;
pub use local_activity::is_local_usage_detail;
mod model;
mod openai_helpers;
mod openai_reset;
pub(crate) use openai_reset::auto_reset_weekly_usage;
mod credential_keys;
mod provider_fetch;
pub(crate) use credential_keys::{
    observe_selected_key, update_anthropic_usage_credentials_with_active,
};
mod recovery;
pub(crate) use recovery::record_denial as record_usage_denial;
mod remote_accounts;
pub use recovery::{confirmed_available_accounts, confirmed_available_at, usage_recovery_cursor};
#[cfg(test)]
pub(crate) use remote_accounts::RemoteUsageTestGuard;
mod startup_snapshot;
pub use accessors::*;
pub use anthropic_reset::{
    AnthropicLimitResetOffer, AnthropicLimitResetOutcome, AnthropicLimitResetUnavailable,
    PendingAnthropicLimitReset, consume_anthropic_limit_reset,
    invalidate_anthropic_usage_reset_state, prepare_anthropic_limit_reset,
};
use api_keys::enqueue_api_key_usage_tasks;
pub(crate) use cache::anthropic_usage_cache_key;
pub use cache::carry_anthropic_usage_across_token_refresh;
pub(crate) use cache::note_openai_unavailability_observed;
pub(crate) use cache::update_anthropic_usage_credentials;
use cache::*;
pub use cache::{
    account_known_exhausted, cached_account_usage_snapshot, cached_account_usage_status_snapshot,
};
pub(crate) use cache::{hydrate_persisted_account_usage, request_account_exhausted};
#[cfg(test)]
pub(crate) use cache::{openai_usage_generation, store_openai_usage_for_generation_then};
pub use claude_code::{
    ClaudeCodeUsageProbe, ClaudeCodeUsageWindow, register_claude_code_usage_probe,
};
pub use disk_cache::{
    export_last_good as export_limits_snapshot, import_last_good as import_limits_snapshot,
};
pub use jcode_usage_types::{
    OpenAiCredits, OpenAiResetCredits, ProviderUsage, ProviderUsageProgress, UsageLimit,
};
pub use model::*;
pub use openai_reset::{
    OpenAiUsageResetOutcome, PendingOpenAiUsageReset, consume_openai_usage_reset,
    invalidate_openai_usage_cache, invalidate_openai_usage_reset_state, prepare_openai_usage_reset,
    prepare_openai_usage_reset_for_account,
};
use provider_fetch::*;
pub use remote_accounts::{
    clear_remote_account_usage, remote_account_banked_resets, remote_account_list,
    remote_account_usage_received, set_remote_account_usage,
};
pub use startup_snapshot::{
    AccountUsageStartupPublisher, hydrate_remote_account_usage,
    hydrate_remote_account_usage_for_generation,
};

use anyhow::{Context, Result};
pub use display::{format_reset_time, format_usage_bar};
use display::{format_token_count, humanize_key, provider_usage_cache_is_fresh};
use openai_helpers::{parse_openai_usage_payload, usage_percent_to_ratio};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

mod active;
pub use active::invalidate_active_anthropic_usage;
use active::*;
mod saved_accounts;
pub use saved_accounts::{
    fetch_saved_account_usage, get_anthropic_usage_for_label_sync, get_openai_usage_for_email_sync,
    get_openai_usage_for_label_sync, refresh_usage_limit_recovery,
};
mod account_probes;
pub use account_probes::{
    account_label_usage_exhausted_sync, account_usage_probe_sync,
    fetch_openai_usage_for_account_sync, fetch_usage_for_access_token,
    fetch_usage_for_account_sync, revalidate_openai_account_exhaustion,
};
#[cfg(test)]
pub(crate) use account_probes::{
    forget_openai_usage_for_label_for_tests, mark_openai_exhaustion_revalidated_for_tests,
    reset_openai_exhaustion_revalidation_for_tests, store_openai_usage_for_label_for_tests,
};
mod anthropic_fetch;
use anthropic_fetch::*;
mod reports;
#[cfg(test)]
pub(crate) use reports::sync_openai_usage_reports_for_tests;
#[cfg(test)]
use reports::*;
pub use reports::{fetch_all_provider_usage, fetch_all_provider_usage_progressive};
mod tasks;
use flight::{cache_anthropic_usage_failure, cache_anthropic_usage_failure_with_hint};
use reports::{sort_reports_most_recent_first, sourced};
use tasks::*;
mod snapshots;
use snapshots::*;
mod accounts;
pub use accounts::{
    AccountUsageProbe, AccountUsageSnapshot, MultiAccountProviderKind, usage_error_retry_at,
    usage_error_with_retry,
};
mod compatible_reports;
mod key_quotas;
use compatible_reports::*;
mod subscription_reports;
use subscription_reports::*;

/// Usage API endpoint
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage?at_wall=1&skip_spend=1";

/// OpenAI ChatGPT usage endpoint
#[cfg(not(test))]
const OPENAI_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

#[cfg(test)]
static TEST_OPENAI_USAGE_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn openai_usage_url() -> Option<String> {
    #[cfg(test)]
    {
        TEST_OPENAI_USAGE_URL
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    #[cfg(not(test))]
    {
        Some(OPENAI_USAGE_URL.to_string())
    }
}

#[cfg(test)]
pub(crate) struct OpenAiUsageUrlGuard(Option<String>);

#[cfg(test)]
impl Drop for OpenAiUsageUrlGuard {
    fn drop(&mut self) {
        *TEST_OPENAI_USAGE_URL
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = self.0.take();
    }
}

/// Only an explicitly supplied loopback endpoint can be contacted by unit tests.
#[cfg(test)]
pub(crate) fn override_openai_usage_url_for_tests(url: String) -> OpenAiUsageUrlGuard {
    assert!(url.starts_with("http://127.0.0.1:"));
    let previous = TEST_OPENAI_USAGE_URL
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .replace(url);
    OpenAiUsageUrlGuard(previous)
}

/// Cache duration (refresh every 5 minutes - usage data is slow-changing)
const CACHE_DURATION: Duration = Duration::from_secs(300);

/// Conservative Anthropic polling policy, not a provider-guaranteed allowance.
const ANTHROPIC_CACHE_DURATION: Duration = Duration::from_secs(900);

/// Error backoff duration (wait 5 minutes before retrying after auth/credential errors)
const ERROR_BACKOFF: Duration = Duration::from_secs(300);

/// Network/transport failures (no HTTP response) are usually momentary, so
/// retry them much sooner than auth or API errors.
const TRANSPORT_ERROR_BACKOFF: Duration = Duration::from_secs(30);

/// How long a last-good OpenAI snapshot may stand in for a failed transport probe.
const TRANSPORT_LAST_GOOD_MAX_AGE: Duration = Duration::from_secs(900);

/// Prefix of OpenAI usage errors where the request never got an HTTP response.
const TRANSPORT_ERROR_PREFIX: &str = "Failed to fetch: ";

/// In-request retry delays for transport failures before giving up.
const TRANSIENT_RETRY_DELAYS_MS: [u64; 2] = [500, 1500];

/// Rate limit backoff duration (wait 15 minutes before retrying after 429 errors)
const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(900);

/// Minimum interval between /usage command fetches (per provider).
const PROVIDER_USAGE_CACHE_TTL: Duration = Duration::from_secs(120);

/// Cache provider probes only. Local activity is projected on every read, not
/// written back with a fresh timestamp or copied between different homes.
struct ProviderUsageCache {
    home: std::path::PathBuf,
    fetched_at: Instant,
    reports: Vec<ProviderUsage>,
}

static PROVIDER_USAGE_CACHE: std::sync::Mutex<Option<ProviderUsageCache>> =
    std::sync::Mutex::new(None);

fn provider_cache_home() -> Option<std::path::PathBuf> {
    match crate::storage::jcode_dir() {
        Ok(home) => Some(home),
        Err(error) => {
            crate::logging::warn(&format!("Skipping provider usage cache: {error}"));
            None
        }
    }
}

fn cached_provider_reports(home: Option<&std::path::Path>) -> (Vec<ProviderUsage>, bool) {
    let Ok(cache) = PROVIDER_USAGE_CACHE.lock() else {
        return Default::default();
    };
    let Some(cache) = cache
        .as_ref()
        .filter(|cache| Some(cache.home.as_path()) == home)
    else {
        return Default::default();
    };
    let now = Instant::now();
    let fresh = !cache.reports.is_empty()
        && cache
            .reports
            .iter()
            .all(|report| provider_usage_cache_is_fresh(now, cache.fetched_at, report));
    (cache.reports.clone(), fresh)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "usage/claude_refresh_source_tests.rs"]
mod claude_refresh_source_tests;
#[cfg(test)]
#[path = "usage/credential_cache_tests.rs"]
mod credential_cache_tests;
