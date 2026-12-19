// Purpose: Coalesce Claude requests and store failures on cancellation or timeout.
// Invariants: Recheck shared state after locking and limit diagnostic details to opaque scopes and bounded hints.
// Outbound module/file tree:
// crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-base/src/usage/disk_cache/locks.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/flight.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests.rs
// ├── crates/jcode-base/src/usage/disk_cache/tests/deadlines.rs
// └── crates/jcode-base/src/usage/flight_tests.rs
//! One Anthropic probe per account, shared by all callers and processes.

use super::*;
use std::sync::{Mutex, OnceLock, Weak};

#[cfg(test)]
#[path = "flight_tests.rs"]
mod tests;

type Flights = HashMap<String, Weak<tokio::sync::Mutex<()>>>;
static FLIGHTS: OnceLock<Mutex<Flights>> = OnceLock::new();

fn flight(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut flights = FLIGHTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    flights.retain(|_, flight| flight.strong_count() > 0);
    if let Some(flight) = flights.get(key).and_then(Weak::upgrade) {
        return flight;
    }
    let flight = Arc::new(tokio::sync::Mutex::new(()));
    flights.insert(key.into(), Arc::downgrade(&flight));
    flight
}

struct CancelledProbe(Option<String>);

impl Drop for CancelledProbe {
    fn drop(&mut self) {
        if let Some(key) = self.0.take() {
            // A dropped timeout future must not leave an uncached miss that
            // immediately starts the same request again. The file lock is still
            // held here, so waiters observe this backoff before making a request.
            let _ = cache_anthropic_usage_failure(
                key,
                "Usage probe cancelled before completion".into(),
            );
        }
    }
}

pub(super) async fn fetch<F, Fut>(key: String, probe: F) -> Result<UsageData>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<UsageData>>,
{
    if let Some(data) = cached_anthropic_usage(&key) {
        return Ok(data);
    }
    let flight = flight(&key);
    let _local = flight.lock().await;
    if let Some(data) = cached_anthropic_usage(&key) {
        return Ok(data);
    }
    let _shared = match disk_cache::lock_probe(&key).await {
        Ok(lock) => lock,
        Err(_) => {
            return cache_anthropic_usage_failure(
                key,
                "Cannot coordinate Anthropic usage cache".into(),
            );
        }
    };
    // Another process may have fetched or entered backoff while we waited.
    if let Some(data) = disk_cache::fresh(&key) {
        store_anthropic_usage(key, data.clone());
        return Ok(data);
    }
    let mut cancellation = CancelledProbe(Some(key.clone()));
    let result = match tokio::time::timeout(Duration::from_secs(15), probe()).await {
        Ok(result) => result,
        Err(_) => cache_anthropic_usage_failure(key, "Usage probe timed out".into()),
    };
    cancellation.0 = None;
    result
}

/// Only an opaque scope hash, status, and bounded Retry-After hint are logged.
/// Never log credentials or response bodies. Drop also records cancellations
/// and body-read timeouts.
pub(super) struct RequestLog {
    scope: String,
    started: Instant,
    pub status: Option<u16>,
    retry_after: Option<String>,
}

impl RequestLog {
    pub fn new(key: &str) -> Self {
        use sha2::{Digest, Sha256};
        let scope = hex::encode(Sha256::digest(key.as_bytes()))[..16].to_string();
        crate::logging::info(&format!("Anthropic usage probe start scope={scope}"));
        Self {
            scope,
            started: Instant::now(),
            status: None,
            retry_after: None,
        }
    }

    pub fn received(&mut self, status: u16, retry_after: Option<&str>) {
        self.status = Some(status);
        self.retry_after = retry_after
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 128
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
            })
            .map(str::to_owned);
    }
}

impl Drop for RequestLog {
    fn drop(&mut self) {
        crate::logging::info(&format!(
            "Anthropic usage probe finish scope={} status={:?} retry_after={:?} duration_ms={} pid={}",
            self.scope,
            self.status,
            self.retry_after,
            self.started.elapsed().as_millis(),
            std::process::id()
        ));
    }
}

/// A failed request keeps any last-known limits, but marks them as stale and
/// shares the error timestamp for cross-process endpoint backoff.
pub(super) fn cache_anthropic_usage_failure(
    cache_key: String,
    message: String,
) -> Result<UsageData> {
    cache_anthropic_usage_failure_with_hint(cache_key, message, None)
}

pub(super) fn cache_anthropic_usage_failure_with_hint(
    cache_key: String,
    message: String,
    retry_after: Option<&str>,
) -> Result<UsageData> {
    let data = disk_cache::store_error_with_hint(&cache_key, &message, retry_after);
    let has_good = data.last_success_at.is_some();
    store_anthropic_usage(cache_key, data.clone());
    if has_good {
        Ok(data)
    } else {
        Err(anyhow::anyhow!(message))
    }
}
