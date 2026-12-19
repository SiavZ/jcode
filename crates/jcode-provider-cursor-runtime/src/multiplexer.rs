// Purpose: Dispatch a native tool result to the receiver registered for its stream UUID.
// Invariants: Release the route lock before asynchronous delivery and remove the registration when its guard drops.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use jcode_provider_core::NativeToolResult;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Clone, Default)]
pub struct ToolResultMultiplexer {
    routes: Arc<Mutex<HashMap<String, mpsc::Sender<NativeToolResult>>>>,
}

impl ToolResultMultiplexer {
    pub fn new() -> Self {
        Self {
            routes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn register(&self, stream_uuid: &str, tx: mpsc::Sender<NativeToolResult>) -> StreamGuard {
        if let Ok(mut routes) = self.routes.lock() {
            routes.insert(stream_uuid.to_string(), tx);
        }
        StreamGuard {
            stream_uuid: stream_uuid.to_string(),
            routes: self.routes.clone(),
        }
    }

    pub fn dispatch(&self, result: NativeToolResult) {
        let stream_uuid = result
            .request_id
            .split(':')
            .next()
            .unwrap_or(&result.request_id);
        let sender = match self.routes.lock() {
            Ok(routes) => routes.get(stream_uuid).cloned(),
            Err(_) => {
                jcode_base::logging::warn(
                    "Cannot dispatch Cursor tool result: route lock poisoned",
                );
                return;
            }
        };
        if let Some(sender) = sender {
            tokio::spawn(async move {
                if sender.send(result).await.is_err() {
                    jcode_base::logging::debug("Cursor turn closed before tool result delivery");
                }
            });
        }
    }
}

pub struct StreamGuard {
    stream_uuid: String,
    routes: Arc<Mutex<HashMap<String, mpsc::Sender<NativeToolResult>>>>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        if let Ok(mut routes) = self.routes.lock() {
            routes.remove(&self.stream_uuid);
        }
    }
}
