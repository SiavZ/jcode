// Purpose: Hold active snapshots and shared per-credential quota maps.
// Invariants: Initialize cells once and avoid waiting for a write lock during active Claude invalidation.
// Outbound module/file tree:
// crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/banked.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage/reports.rs
// └── crates/jcode-base/src/usage/saved_accounts.rs
use super::*;

#[derive(Default)]
pub(super) struct ActiveUsage {
    pub(super) key: Option<String>,
    pub(super) data: UsageData,
}

pub(super) static USAGE: tokio::sync::OnceCell<Arc<RwLock<ActiveUsage>>> =
    tokio::sync::OnceCell::const_new();

pub fn invalidate_active_anthropic_usage() {
    if let Some(usage) = USAGE.get()
        && let Ok(mut data) = usage.try_write()
    {
        *data = ActiveUsage::default();
    }
}

pub(super) async fn get_usage() -> Arc<RwLock<ActiveUsage>> {
    USAGE
        .get_or_init(|| async { Arc::new(RwLock::new(ActiveUsage::default())) })
        .await
        .clone()
}

pub(super) static OPENAI_USAGE: tokio::sync::OnceCell<Arc<RwLock<OpenAIUsageData>>> =
    tokio::sync::OnceCell::const_new();

pub(super) async fn get_openai_usage_cell() -> Arc<RwLock<OpenAIUsageData>> {
    OPENAI_USAGE
        .get_or_init(|| async { Arc::new(RwLock::new(OpenAIUsageData::default())) })
        .await
        .clone()
}

/// Shared Anthropic usage cache used by the info widget, `/usage`, and
/// multi-account fallback logic so they don't hammer the same endpoint through
/// separate code paths.
pub(super) static ANTHROPIC_USAGE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<String, UsageData>>,
> = std::sync::OnceLock::new();

/// Shared OpenAI usage cache keyed by account label/token prefix.
pub(super) static OPENAI_ACCOUNT_USAGE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<String, OpenAIUsageData>>,
> = std::sync::OnceLock::new();

pub(super) fn anthropic_usage_cache() -> &'static std::sync::Mutex<HashMap<String, UsageData>> {
    ANTHROPIC_USAGE_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub(super) fn openai_usage_cache() -> &'static std::sync::Mutex<HashMap<String, OpenAIUsageData>> {
    OPENAI_ACCOUNT_USAGE_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
