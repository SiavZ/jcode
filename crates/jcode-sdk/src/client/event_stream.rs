// Purpose: Read events from one subscription and wait for a history snapshot without losing events.
// Invariants: Events that arrive before a snapshot stay available and dropping the stream ends the subscription.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/event_stream.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/errors.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/event_stream.rs
// └── crates/jcode-sdk/src/client.rs
use super::{Inner, JcodeClient, unexpected};
use crate::errors::{Error, ErrorKind, Result};
use jcode_harness_api::{ApiEvent, ApiRequest, HistoryMessage};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// A subscription to the event stream.
///
/// Streaming events are fanned out to every live subscription, so an app can
/// have one loop rendering the attached session while another waits for a
/// single acknowledgement without either stealing frames from the other.
pub struct EventStream {
    pub(super) rx: Receiver<(u64, ApiEvent)>,
    pub(super) lookahead: Cell<Option<(u64, ApiEvent)>>,
    pub(super) id: u64,
    pub(super) inner: Arc<Inner>,
}

/// One history reply and the unread events this subscription received before it.
/// These events may overlap the snapshot. Later events remain on the stream.
pub struct HistorySnapshot {
    pub messages: Vec<HistoryMessage>,
    pub images: Vec<jcode_harness_api::RenderedImage>,
    pub preceding: Vec<ApiEvent>,
}

impl EventStream {
    /// Block for the next event. `None` once the connection closes.
    pub fn next(&self) -> Option<ApiEvent> {
        self.lookahead
            .take()
            .or_else(|| self.rx.recv().ok())
            .map(|(_, event)| event)
    }

    /// Block for the next event, up to `timeout`.
    pub fn next_timeout(&self, timeout: Duration) -> Option<ApiEvent> {
        self.lookahead
            .take()
            .or_else(|| self.rx.recv_timeout(timeout).ok())
            .map(|(_, event)| event)
    }

    /// Bootstrap a transcript without a subscribe-after-history gap. Unlike
    /// draining until timeout, the reader's frame order gives a fixed boundary
    /// even if the next (possibly identical) prompt arrives immediately.
    /// A failed request leaves all unread events on the stream.
    pub fn history_snapshot(
        &self,
        client: &JcodeClient,
        session_id: &str,
    ) -> Result<HistorySnapshot> {
        if !Arc::ptr_eq(&self.inner, &client.inner) {
            return Err(Error::new(
                ErrorKind::InvalidOption,
                "history and events must use the same connection",
            ));
        }
        let (reply, boundary) = client.request_ordered(
            ApiRequest::GetHistory {
                session_id: session_id.to_owned(),
            },
            self.inner.request_timeout,
        )?;
        let (messages, images) = match reply.event {
            ApiEvent::History {
                session_id: id,
                messages,
                images,
            } if id == session_id => (messages, images),
            ApiEvent::Error { code, message } => {
                return Err(Error::new(ErrorKind::Harness(code), message));
            }
            other => return Err(unexpected("history for the requested session", &other)),
        };
        let mut preceding = Vec::new();
        while let Some((order, event)) = self.lookahead.take().or_else(|| self.rx.try_recv().ok()) {
            if order > boundary {
                self.lookahead.set(Some((order, event)));
                break;
            }
            preceding.push(event);
        }
        Ok(HistorySnapshot {
            messages,
            images,
            preceding,
        })
    }
}

impl Iterator for EventStream {
    type Item = ApiEvent;
    fn next(&mut self) -> Option<ApiEvent> {
        EventStream::next(self)
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        if let Ok(mut subs) = self.inner.subscribers.lock() {
            subs.retain(|(id, _, _)| *id != self.id);
        }
    }
}
