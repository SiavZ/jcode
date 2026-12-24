// Purpose: Decode and scale images on a background worker before they are drawn.
// Invariants: One request per image is in flight, and a full queue keeps the newest request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/prewarm.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm_failures.rs
// └── external: std [runtime]
use super::payloads::{materialize_visible, payload_restage_requested};
use super::prewarm_failures::{
    PREWARM_FIT_FAILURES, PREWARM_MATERIALIZE_FAILURES, PrewarmRequest, prewarm_failures_exhausted,
    record_fit_failure, record_materialize_failure,
};
use crate::tui::mermaid;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock, mpsc};

const PREWARM_QUEUE_CAPACITY: usize = 32;

static PREWARM_TX: OnceLock<mpsc::SyncSender<PrewarmRequest>> = OnceLock::new();

/// Requests queued or in flight, so a 60fps scroll doesn't enqueue the same
/// image dozens of times before the worker finishes it. Dedup by image id, not
/// exact geometry: during a live resize only one request per image may consume
/// CPU; completion triggers a repaint that queues the newest geometry if needed.
static PREWARM_INFLIGHT: LazyLock<Mutex<HashSet<u64>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// A full bounded channel must not drop the newest visible request. Keep one
/// coalesced overflow request; the worker drains it after every queued job.
static PREWARM_OVERFLOW: LazyLock<Mutex<Option<PrewarmRequest>>> =
    LazyLock::new(|| Mutex::new(None));

static PREWARM_RETRY_NEEDED: AtomicBool = AtomicBool::new(false);

fn prewarm_sender() -> &'static mpsc::SyncSender<PrewarmRequest> {
    PREWARM_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<PrewarmRequest>(PREWARM_QUEUE_CAPACITY);
        if let Err(err) = std::thread::Builder::new()
            .name("jcode-inline-image-prewarm".to_string())
            .spawn(move || prewarm_worker(rx))
        {
            crate::logging::warn(&format!(
                "Failed to spawn inline-image prewarm worker; first view will decode on the UI thread: {}",
                err
            ));
        }
        tx
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrewarmOutcome {
    Prepared,
    SourceMissing,
    MaterializeFailed,
    FitFailed,
}

fn prepare_prewarm_request(req: PrewarmRequest) -> PrewarmOutcome {
    if !materialize_visible(req.id) {
        return if payload_restage_requested(req.id) {
            PrewarmOutcome::SourceMissing
        } else {
            PrewarmOutcome::MaterializeFailed
        };
    }
    match mermaid::inline_fit_readiness(req.id, req.target_cols, req.target_rows, true) {
        mermaid::InlineFitReadiness::Ready | mermaid::InlineFitReadiness::Unsupported => {
            PrewarmOutcome::Prepared
        }
        mermaid::InlineFitReadiness::NeedsPrewarm => {
            if mermaid::prewarm_inline_fit_state(req.id, req.target_cols, req.target_rows, true) {
                PrewarmOutcome::Prepared
            } else {
                PrewarmOutcome::FitFailed
            }
        }
    }
}

fn finish_prewarm_request(req: PrewarmRequest, prepare: fn(PrewarmRequest) -> PrewarmOutcome) {
    // A decoder panic must not kill the only worker: every queued image would stay in flight.
    let outcome = jcode_tui_style::catch_recoverable_panic(|| prepare(req))
        .unwrap_or(PrewarmOutcome::MaterializeFailed);
    match outcome {
        PrewarmOutcome::Prepared => {
            if let Ok(mut failures) = PREWARM_MATERIALIZE_FAILURES.lock() {
                failures.remove(&req.id);
            }
            if let Ok(mut failures) = PREWARM_FIT_FAILURES.lock() {
                failures.remove(&req);
            }
        }
        PrewarmOutcome::SourceMissing => {}
        PrewarmOutcome::MaterializeFailed => record_materialize_failure(req.id),
        PrewarmOutcome::FitFailed => record_fit_failure(req),
    }
    if let Ok(mut inflight) = PREWARM_INFLIGHT.lock() {
        inflight.remove(&req.id);
    }
    if outcome == PrewarmOutcome::Prepared {
        crate::bus::Bus::global().publish(crate::bus::BusEvent::MermaidRenderCompleted);
    }
}

fn prewarm_worker(rx: mpsc::Receiver<PrewarmRequest>) {
    for req in rx {
        finish_prewarm_request(req, prepare_prewarm_request);
        // A producer never blocks the UI on a full channel. Drain the newest
        // coalesced overflow request before waiting on the channel again.
        while let Some(overflow) = PREWARM_OVERFLOW
            .lock()
            .ok()
            .and_then(|mut pending| pending.take())
        {
            finish_prewarm_request(overflow, prepare_prewarm_request);
        }
        if PREWARM_RETRY_NEEDED.swap(false, Ordering::AcqRel) {
            // At least one older coalesced request was displaced. Space has now
            // been made, so repaint once and let the current viewport resubmit
            // whichever geometry is still relevant.
            crate::bus::Bus::global().publish(crate::bus::BusEvent::MermaidRenderCompleted);
        }
    }
}

fn coalesce_overflow(req: PrewarmRequest) {
    let displaced = PREWARM_OVERFLOW
        .lock()
        .ok()
        .and_then(|mut pending| pending.replace(req));
    if let Some(displaced) = displaced
        && displaced.id != req.id
        && let Ok(mut inflight) = PREWARM_INFLIGHT.lock()
    {
        inflight.remove(&displaced.id);
        PREWARM_RETRY_NEEDED.store(true, Ordering::Release);
    }
}

/// Make sure image `id` can be drawn cheaply this frame.
///
/// Returns true when the draw path can run now without heavy work (image
/// decoded and, on Kitty, scale+transmit state matches the placeholder
/// geometry). Returns false after scheduling background preparation; the
/// caller should skip drawing this frame and rely on the completion nudge to
/// repaint.
pub(crate) fn ensure_drawable(id: u64, target_cols: u16, target_rows: u16) -> bool {
    let materialized = mermaid::inline_image_is_materialized(id);
    let readiness = if materialized {
        mermaid::inline_fit_readiness(id, target_cols, target_rows, true)
    } else {
        // Not decoded yet. On any protocol the first draw would block on a
        // full decode, so prewarm regardless of protocol support.
        mermaid::InlineFitReadiness::NeedsPrewarm
    };

    match readiness {
        mermaid::InlineFitReadiness::Ready => true,
        mermaid::InlineFitReadiness::Unsupported => {
            // No picker or video export. Materialization is still useful so a
            // picker becoming available later can draw without decoding here.
            if materialized {
                true
            } else {
                schedule_prewarm(id, target_cols, target_rows);
                false
            }
        }
        mermaid::InlineFitReadiness::NeedsPrewarm => {
            schedule_prewarm(id, target_cols, target_rows);
            false
        }
    }
}

fn schedule_prewarm(id: u64, target_cols: u16, target_rows: u16) {
    let req = PrewarmRequest {
        id,
        target_cols,
        target_rows,
    };
    if prewarm_failures_exhausted(req) {
        return;
    }
    if let Ok(mut inflight) = PREWARM_INFLIGHT.lock()
        && !inflight.insert(id)
    {
        return;
    }
    match prewarm_sender().try_send(req) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(req)) => {
            // Keep the UI thread non-blocking without dropping the newest
            // request. The single worker drains this coalesced slot after every
            // channel job, including failed ones that do not publish a repaint.
            coalesce_overflow(req);
        }
        Err(mpsc::TrySendError::Disconnected(req)) => {
            if let Ok(mut inflight) = PREWARM_INFLIGHT.lock() {
                inflight.remove(&id);
            }
            // Thread creation failure is rare; preserve correctness by doing the
            // complete preparation synchronously instead of leaving Kitty images
            // permanently blank after materialization alone.
            match prepare_prewarm_request(req) {
                PrewarmOutcome::Prepared => {
                    crate::bus::Bus::global().publish(crate::bus::BusEvent::MermaidRenderCompleted);
                }
                PrewarmOutcome::SourceMissing => {}
                PrewarmOutcome::MaterializeFailed => record_materialize_failure(req.id),
                PrewarmOutcome::FitFailed => record_fit_failure(req),
            }
        }
    }
}

/// Warm an inline image that is *not* on screen yet so it is ready to draw the
/// instant it scrolls into view. Unlike [`ensure_drawable`], this never blocks
/// and never draws: if the image still needs decode/scale/transmit work it is
/// scheduled on the background prewarm worker (deduped against in-flight and
/// already-warm state), otherwise it is a cheap no-op.
///
/// Callers pass the same `(target_cols, target_rows)` placeholder geometry the
/// draw path will use, so the prewarmed Kitty fit-state matches exactly and the
/// first on-screen frame hits the `Ready` fast path with no rescale.
pub(crate) fn prefetch(id: u64, target_cols: u16, target_rows: u16) {
    let readiness = if mermaid::inline_image_is_materialized(id) {
        mermaid::inline_fit_readiness(id, target_cols, target_rows, true)
    } else {
        mermaid::InlineFitReadiness::NeedsPrewarm
    };
    match readiness {
        // Already drawable, or no terminal protocol is currently available.
        mermaid::InlineFitReadiness::Ready | mermaid::InlineFitReadiness::Unsupported => {}
        mermaid::InlineFitReadiness::NeedsPrewarm => {
            schedule_prewarm(id, target_cols, target_rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panicking_prewarm_releases_the_image_and_counts_a_failure() {
        let req = PrewarmRequest {
            id: 0x5052_4557_4152_4d02,
            target_cols: 10,
            target_rows: 4,
        };
        PREWARM_INFLIGHT.lock().unwrap().insert(req.id);

        finish_prewarm_request(req, |_| panic!("decoder panic"));

        assert!(!PREWARM_INFLIGHT.lock().unwrap().contains(&req.id));
        assert_eq!(
            PREWARM_MATERIALIZE_FAILURES.lock().unwrap().remove(&req.id),
            Some(1)
        );
    }
}
