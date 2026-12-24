// Purpose: Dispatch a native tool result to the receiver registered for its stream UUID.
// Invariants: Use nonblocking delivery under the route lock and remove failed routes and dropped registrations.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests/lifetime.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use anyhow::{Context, Result};
use jcode_provider_core::NativeToolResult;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Clone, Default)]
pub struct ToolResultMultiplexer {
    pub(crate) routes: Arc<Mutex<HashMap<String, mpsc::Sender<NativeToolResult>>>>,
}

impl ToolResultMultiplexer {
    pub fn new() -> Self {
        Self {
            routes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn register(&self, stream_uuid: &str, tx: mpsc::Sender<NativeToolResult>) -> StreamGuard {
        let mut routes = self.routes.lock().unwrap_or_else(|err| err.into_inner());
        routes.insert(stream_uuid.to_string(), tx);
        StreamGuard {
            stream_uuid: stream_uuid.to_string(),
            routes: self.routes.clone(),
        }
    }

    pub fn dispatch(&self, result: NativeToolResult) -> Result<()> {
        let stream_uuid = result
            .request_id
            .split_once(':')
            .map_or(result.request_id.as_str(), |(stream, _)| stream)
            .to_owned();
        let mut routes = self.routes.lock().unwrap_or_else(|err| err.into_inner());
        let sender = routes
            .get(&stream_uuid)
            .context("Late or unroutable Cursor native tool result")?;
        // Never start an unbounded number of detached sends, or let one
        // stalled stream block callbacks for all other provider forks. Closing
        // a failed route makes that turn fail instead of losing a receipt.
        if let Err(error) = sender.try_send(result) {
            routes.remove(&stream_uuid);
            anyhow::bail!("Cursor native tool result route failed: {error}");
        }
        Ok(())
    }
}

pub struct StreamGuard {
    stream_uuid: String,
    routes: Arc<Mutex<HashMap<String, mpsc::Sender<NativeToolResult>>>>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.routes
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&self.stream_uuid);
    }
}
