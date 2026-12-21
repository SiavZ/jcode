// Purpose: Resolve pending requests and fan out unsolicited events on the reader thread.
// Invariants: Expired request replies stay private. A disconnect publishes the reason before dropping waiters.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/reader.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// └── external: std [runtime]
use super::*;

/// The reader thread: correlates replies, fans stream events out.
pub(super) fn spawn_reader(inner: Arc<Inner>, mut reader: Box<dyn BufRead + Send>) {
    std::thread::spawn(move || {
        // One reader orders both channels. This is a local receipt order,
        // not a daemon message ID or a persisted session revision.
        let mut order = 0u64;
        loop {
            let frame = match read_frame::<_, ServerFrame>(&mut reader) {
                Ok(frame) => frame,
                Err(error) => {
                    // Publish before closing pending requests/subscriptions, so
                    // awakened callers observe the actual cause, not generic EOF.
                    if let Ok(mut reason) = inner.disconnect_reason.lock() {
                        *reason = Some(error.into());
                    }
                    break;
                }
            };
            // Unknown kinds are skipped silently, per the protocol's
            // forward-compatibility rule.
            if matches!(frame.event, ApiEvent::Unknown) {
                continue;
            }
            order += 1;
            // Odd ids are requests, even ids are notifications whose errors
            // must still reach the stream (e.g. a rejected send_message).
            if let Some(reply_to) = frame.reply_to.filter(|id| id % 2 == 1) {
                let waiter = inner
                    .pending
                    .lock()
                    .ok()
                    .and_then(|mut pending| pending.remove(&reply_to));
                if let Some(waiter) = waiter {
                    let _ = waiter.send((frame, order));
                }
                // A reply after timeout still belongs to the expired request.
                continue;
            }
            // Not a reply anyone is waiting on: a stream event. Dead
            // subscriptions are dropped here as well as in `EventStream::drop`,
            // so a leaked stream cannot grow the fan-out list forever.
            if let Ok(mut subs) = inner.subscribers.lock() {
                let session = frame.event.session_id();
                subs.retain(|(_, filter, sink)| {
                    match (filter, session) {
                        // A filtered subscription only wants its own session's
                        // events. Events that name *no* session still go to it:
                        // `error` is the one that matters, since the harness
                        // sends it instead of `turn_done`, and dropping it
                        // leaves a turn waiting forever for an end that will
                        // never come.
                        (Some(want), Some(got)) if want != got => true,
                        _ => sink.send((order, frame.event.clone())).is_ok(),
                    }
                });
            }
        }
        if let Some(shutdown) = &inner.shutdown {
            shutdown();
        }
        inner.closed.store(true, Ordering::Relaxed);
        // Fail everything in flight rather than leaving callers blocked on a
        // reply that can never arrive.
        if let Ok(mut pending) = inner.pending.lock() {
            pending.clear();
        }
        if let Ok(mut subs) = inner.subscribers.lock() {
            subs.clear();
        }
    });
}
