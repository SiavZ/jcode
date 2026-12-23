// Purpose: Queue ordered protocol bytes, format interrupt diagnostics and send detached control notifications.
// Invariants: Avoid blocking the UI on a socket write. Decrement pending counts on write or enqueue failure and bound detached writes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend/writer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend/writer.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend_auth.rs
// └── crates/jcode-tui/src/tui/backend_protocol_io.rs
use super::*;

impl RemoteConnection {
    pub(super) fn interrupt_request_log_fields(
        &self,
        request: &Request,
        trigger: Option<&str>,
    ) -> Option<String> {
        let trigger = trigger.unwrap_or("unspecified");
        let base = |kind: &str, id: u64| {
            format!(
                "kind={} id={} trigger={} session={:?} client_instance={:?}",
                kind, id, trigger, self.session_id, self.client_instance_id
            )
        };

        match request {
            Request::Cancel { id, .. } => Some(base("cancel", *id)),
            Request::SoftInterrupt {
                id,
                content,
                urgent,
                ..
            } => Some(format!(
                "{} urgent={} content_bytes={} content_chars={}",
                base("soft_interrupt", *id),
                urgent,
                content.len(),
                content.chars().count()
            )),
            Request::CancelSoftInterrupts { id, .. } => Some(base("cancel_soft_interrupts", *id)),
            Request::BackgroundTool { id } => Some(base("background_tool", *id)),
            _ => None,
        }
    }

    /// Queue bytes for the connection writer task, spawning it on first use.
    /// Never waits on the socket, so the caller keeps draining server events.
    /// The returned receiver resolves with the write result.
    pub(super) fn enqueue_outbound(
        &self,
        bytes: Vec<u8>,
    ) -> Result<tokio::sync::oneshot::Receiver<std::result::Result<(), String>>> {
        let mut slot = self.outbound.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_none_or(|tx| tx.is_closed()) {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<OutboundWrite>();
            let writer = Arc::clone(&self.writer);
            // Writes dropped with a dead writer task never flushed.
            self.outbound_pending
                .store(0, std::sync::atomic::Ordering::Release);
            let pending = Arc::clone(&self.outbound_pending);
            tokio::spawn(async move {
                while let Some((bytes, done)) = rx.recv().await {
                    let mut w = writer.lock().await;
                    let result = w.write_all(&bytes).await;
                    drop(w);
                    pending.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                    let failed = result.is_err();
                    if done
                        .send(result.map_err(|error| error.to_string()))
                        .is_err()
                    {
                        crate::logging::debug("Remote write acknowledgement receiver closed");
                    }
                    if failed {
                        crate::logging::warn("Remote writer task stopped after write error");
                        break;
                    }
                }
            });
            *slot = Some(tx);
        }
        let sender = slot
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("remote connection writer unavailable"))?;
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        self.outbound_pending
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        sender.send((bytes, done_tx)).map_err(|_| {
            self.outbound_pending
                .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            anyhow::anyhow!("remote connection writer closed")
        })?;
        Ok(done_rx)
    }

    pub(super) fn send_request_detached(&self, request: Request, label: &'static str) {
        let writer = Arc::clone(&self.writer);
        tokio::spawn(async move {
            let json = match serde_json::to_string(&request) {
                Ok(json) => json + "\n",
                Err(error) => {
                    crate::logging::warn(&format!(
                        "Failed to serialize detached remote request {}: {}",
                        label, error
                    ));
                    return;
                }
            };

            let write_future = async {
                let mut w = writer.lock().await;
                w.write_all(json.as_bytes()).await
            };

            match tokio::time::timeout(DETACHED_REQUEST_TIMEOUT, write_future).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    crate::logging::warn(&format!(
                        "Detached remote request {} failed: {}",
                        label, error
                    ));
                }
                Err(_) => {
                    crate::logging::warn(&format!(
                        "Detached remote request {} timed out after {:?}",
                        label, DETACHED_REQUEST_TIMEOUT
                    ));
                }
            }
        });
    }
}
