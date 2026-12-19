// Purpose: Dispatch background and bounded blocking telemetry and flush pending work on shutdown.
// Invariants: Apply category checks before dispatch, isolate transcripts and persist spend before waking replay.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// └── crates/jcode-telemetry-core/src/usage.rs
use super::*;

#[cfg(not(test))]
const BACKGROUND_QUEUE_CAPACITY: usize = 2048;

#[cfg(not(test))]
static TELEMETRY_QUEUE_OVERFLOW_WARNED: AtomicBool = AtomicBool::new(false);
#[cfg(not(test))]
static TELEMETRY_BACKGROUND_SENDER: Mutex<Option<SyncSender<Value>>> = Mutex::new(None);
#[cfg(not(test))]
static TRANSCRIPT_BACKGROUND_SENDER: Mutex<Option<SyncSender<Value>>> = Mutex::new(None);

#[derive(Debug, Clone, Copy)]
pub(super) enum DeliveryMode {
    Background,
    Blocking(Duration),
}

pub(super) const TRACKING_VERSION: u32 = 2;

/// Legacy lifecycle events cannot attribute logical Agent ownership because
/// their accumulator is a process singleton. Preserve the event, not the old
/// mtime-derived numbers. Dedicated guard events are the v2 source of truth.
fn mark_legacy_concurrency_unavailable(payload: &mut Value) {
    if !matches!(
        payload["event"].as_str(),
        Some("session_start" | "session_end" | "session_crash")
    ) {
        return;
    }
    payload["concurrency_tracking_version"] = TRACKING_VERSION.into();
    payload["concurrency_tracking_scope"] = "legacy_process_global".into();
    payload["concurrency_tracking_available"] = false.into();
    if let Some(object) = payload.as_object_mut() {
        for key in [
            "active_sessions_at_start",
            "other_active_sessions_at_start",
            "max_concurrent_sessions",
            "multi_sessioned",
        ] {
            object.remove(key);
        }
    }
}

/// Background payloads queued but not yet delivered (or abandoned).
static TELEMETRY_IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Block until queued background telemetry has been delivered, or `timeout`
/// elapses. For short-lived processes, such as `jcode-desktop --update`, that
/// exit right after recording an event.
pub fn flush_pending(timeout: std::time::Duration) {
    let deadline = std::time::Instant::now() + timeout;
    #[cfg(not(test))]
    usage_outbox::wake();
    while (TELEMETRY_IN_FLIGHT.load(std::sync::atomic::Ordering::Acquire) > 0
        || durable_usage_pending())
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn durable_usage_pending() -> bool {
    #[cfg(not(test))]
    {
        usage_outbox::has_pending()
    }
    #[cfg(test)]
    {
        false
    }
}

pub(super) fn spawn_background_worker<F>(
    capacity: usize,
    mut deliver: F,
) -> std::io::Result<SyncSender<Value>>
where
    F: FnMut(Value) + Send + 'static,
{
    let (sender, receiver) = sync_channel(capacity);
    std::thread::Builder::new()
        .name("jcode-telemetry".to_string())
        .spawn(move || {
            while let Ok(payload) = receiver.recv() {
                deliver(payload);
            }
        })?;
    Ok(sender)
}

#[cfg(not(test))]
fn background_sender() -> Option<SyncSender<Value>> {
    delivery_resource(&TELEMETRY_BACKGROUND_SENDER, "background worker", || {
        spawn_background_worker(BACKGROUND_QUEUE_CAPACITY, |payload| {
            if !post_payload_with_retry(payload, ASYNC_SEND_TIMEOUT) {
                logging::debug("background telemetry delivery unsuccessful");
            }
            TELEMETRY_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
        })
    })
}

#[cfg(not(test))]
fn transcript_background_sender() -> Option<SyncSender<Value>> {
    delivery_resource(&TRANSCRIPT_BACKGROUND_SENDER, "transcript worker", || {
        spawn_background_worker(64, |payload| {
            if !post_transcript_payload(payload, ASYNC_SEND_TIMEOUT) {
                logging::debug("transcript telemetry delivery unsuccessful");
            }
        })
    })
}

#[cfg(test)]
pub(super) fn send_transcript_payload(payload: Value) -> bool {
    if let Ok(mut emitted) = TEST_EMITTED_PAYLOADS.lock() {
        emitted.push(payload);
    }
    true
}

#[cfg(not(test))]
pub(super) fn send_transcript_payload(payload: Value) -> bool {
    let Some(sender) = transcript_background_sender() else {
        return false;
    };
    match sender.try_send(payload) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            logging::warn("transcript upload queue is full; dropping transcript");
            false
        }
        Err(TrySendError::Disconnected(_)) => {
            logging::warn("transcript upload worker stopped; dropping transcript");
            false
        }
    }
}

pub(super) fn send_background_event(name: &str, payload: serde_json::Result<Value>) {
    match payload {
        Ok(value) => {
            if !send_payload(value, DeliveryMode::Background) {
                logging::debug(&format!("telemetry {name} was not queued"));
            }
        }
        Err(err) => logging::error(&format!("failed to serialize telemetry {name}: {err}")),
    }
}

#[cfg(test)]
pub(super) fn send_payload(mut payload: serde_json::Value, mode: DeliveryMode) -> bool {
    mark_legacy_concurrency_unavailable(&mut payload);
    tests::TEST_DELIVERY_MODES.lock().unwrap().push(mode);
    if let Ok(mut emitted) = TEST_EMITTED_PAYLOADS.lock() {
        emitted.push(payload);
    }
    true
}

#[cfg(not(test))]
pub(super) fn send_payload(mut payload: serde_json::Value, mode: DeliveryMode) -> bool {
    if !categories::payload_allowed(&payload) {
        return false;
    }
    mark_legacy_concurrency_unavailable(&mut payload);
    // Usage events bypass the volatile activity queue. A process exit, queue
    // overflow, or retry exhaustion must not discard the authoritative spend.
    if payload["event"] == "usage_report" {
        return usage_outbox::enqueue(payload);
    }
    usage_outbox::wake();
    match mode {
        DeliveryMode::Background => {
            if TELEMETRY_PERMANENTLY_REJECTED.load(Ordering::Relaxed) {
                return false;
            }
            let Some(sender) = background_sender() else {
                return false;
            };
            logging::debug("queueing telemetry payload for background delivery");
            TELEMETRY_IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
            match sender.try_send(payload) {
                Ok(()) => {
                    TELEMETRY_QUEUE_OVERFLOW_WARNED.store(false, Ordering::Relaxed);
                    true
                }
                Err(TrySendError::Full(_)) => {
                    TELEMETRY_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
                    if !TELEMETRY_QUEUE_OVERFLOW_WARNED.swap(true, Ordering::Relaxed) {
                        logging::warn(&format!(
                            "telemetry background queue is full (capacity={BACKGROUND_QUEUE_CAPACITY}); dropping events until delivery catches up"
                        ));
                    }
                    false
                }
                Err(TrySendError::Disconnected(_)) => {
                    TELEMETRY_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
                    logging::warn("telemetry background worker stopped; dropping payload");
                    false
                }
            }
        }
        DeliveryMode::Blocking(timeout) => {
            logging::debug(&format!(
                "sending telemetry payload with blocking timeout={}ms",
                timeout.as_millis()
            ));
            if tokio::runtime::Handle::try_current().is_ok() {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                if let Err(err) = std::thread::Builder::new().spawn(move || {
                    if tx.send(post_payload(payload, timeout)).is_err() {
                        logging::debug("blocking telemetry caller stopped waiting");
                    }
                }) {
                    logging::warn(&format!("failed to start blocking telemetry worker: {err}"));
                    return false;
                }
                rx.recv_timeout(timeout).unwrap_or_else(|err| {
                    logging::debug(&format!("blocking telemetry result unavailable: {err}"));
                    false
                })
            } else {
                post_payload(payload, timeout)
            }
        }
    }
}
