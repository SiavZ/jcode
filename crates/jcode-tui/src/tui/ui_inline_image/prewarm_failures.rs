// Purpose: Count failed decode and fit attempts for each image.
// Invariants: An image is skipped after the attempt limit until a new payload is registered.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/prewarm_failures.rs
// ├── crates/jcode-logging/src/sink.rs
// └── external: std [runtime]
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// One pending prewarm request: build everything needed to draw image `id`
/// at the given placeholder geometry (decode payload, write cache file, scale
/// to the target box, escape-encode for Kitty).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PrewarmRequest {
    pub(super) id: u64,
    pub(super) target_cols: u16,
    pub(super) target_rows: u16,
}

/// Per-image count of failed materialize attempts. Without this memo an
/// undecodable payload (or one evicted from the registry) would loop forever:
/// draw schedules a prewarm, the worker fails and nudges a repaint, the
/// repaint reschedules the same prewarm. After
/// [`PREWARM_FAILURE_MAX_ATTEMPTS`] failures the id is skipped until
/// [`register_payload`] sees a fresh payload for it.
pub(super) static PREWARM_MATERIALIZE_FAILURES: LazyLock<Mutex<HashMap<u64, u8>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) static PREWARM_FIT_FAILURES: LazyLock<Mutex<HashMap<PrewarmRequest, u8>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) const PREWARM_FAILURE_MAX_ATTEMPTS: u8 = 3;

/// Bound the failure memo; it only holds pathological ids, so if it fills up
/// something is systemically wrong and starting over is harmless.
const PREWARM_FAILURES_MAX: usize = 512;

pub(super) fn prewarm_failures_exhausted(req: PrewarmRequest) -> bool {
    let materialize_exhausted = PREWARM_MATERIALIZE_FAILURES
        .lock()
        .ok()
        .and_then(|failures| failures.get(&req.id).copied())
        .is_some_and(|count| count >= PREWARM_FAILURE_MAX_ATTEMPTS);
    materialize_exhausted
        || PREWARM_FIT_FAILURES
            .lock()
            .ok()
            .and_then(|failures| failures.get(&req).copied())
            .is_some_and(|count| count >= PREWARM_FAILURE_MAX_ATTEMPTS)
}

pub(super) fn record_materialize_failure(id: u64) {
    if let Ok(mut failures) = PREWARM_MATERIALIZE_FAILURES.lock() {
        if failures.len() >= PREWARM_FAILURES_MAX && !failures.contains_key(&id) {
            failures.clear();
        }
        let count = failures.entry(id).or_insert(0);
        *count = count.saturating_add(1);
        if *count == PREWARM_FAILURE_MAX_ATTEMPTS {
            crate::logging::warn(&format!(
                "inline image {id:#018x} failed to decode/materialize {} times; \
                 suspending all geometries until its payload is re-registered",
                PREWARM_FAILURE_MAX_ATTEMPTS
            ));
        }
    }
}

pub(super) fn record_fit_failure(req: PrewarmRequest) {
    if let Ok(mut failures) = PREWARM_FIT_FAILURES.lock() {
        if failures.len() >= PREWARM_FAILURES_MAX && !failures.contains_key(&req) {
            failures.clear();
        }
        let count = failures.entry(req).or_insert(0);
        *count = count.saturating_add(1);
        if *count == PREWARM_FAILURE_MAX_ATTEMPTS {
            crate::logging::warn(&format!(
                "inline image {:#018x} failed to fit at {}x{} {} times; \
                 suspending this geometry until its payload is re-registered",
                req.id, req.target_cols, req.target_rows, PREWARM_FAILURE_MAX_ATTEMPTS
            ));
        }
    }
}
