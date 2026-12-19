// Purpose: Connect Mermaid logging, redraw notifications and process memory sampling to host callbacks.
// Invariants: Install each callback once and tolerate missing hooks without requiring a running host.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/hooks.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// └── crates/jcode-tui-mermaid/src/widget_draw.rs
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemorySnapshot {
    pub rss_bytes: Option<u64>,
    pub peak_rss_bytes: Option<u64>,
    pub virtual_bytes: Option<u64>,
}

static LOG_INFO_HOOK: OnceLock<fn(&str)> = OnceLock::new();
static LOG_WARN_HOOK: OnceLock<fn(&str)> = OnceLock::new();
static RENDER_COMPLETED_HOOK: OnceLock<fn()> = OnceLock::new();
static MEMORY_SNAPSHOT_HOOK: OnceLock<fn() -> ProcessMemorySnapshot> = OnceLock::new();

pub fn set_log_hooks(info: fn(&str), warn: fn(&str)) {
    LOG_INFO_HOOK.get_or_init(|| info);
    LOG_WARN_HOOK.get_or_init(|| warn);
}

pub fn set_render_completed_hook(hook: fn()) {
    RENDER_COMPLETED_HOOK.get_or_init(|| hook);
}

pub fn set_memory_snapshot_hook(hook: fn() -> ProcessMemorySnapshot) {
    MEMORY_SNAPSHOT_HOOK.get_or_init(|| hook);
}

pub(crate) fn log_info(message: &str) {
    if let Some(hook) = LOG_INFO_HOOK.get() {
        hook(message);
    }
}

pub(crate) fn log_warn(message: &str) {
    if let Some(hook) = LOG_WARN_HOOK.get() {
        hook(message);
    }
}

pub(crate) fn notify_render_completed() {
    if let Some(hook) = RENDER_COMPLETED_HOOK.get() {
        hook();
    }
}

pub(crate) fn process_memory_snapshot() -> ProcessMemorySnapshot {
    MEMORY_SNAPSHOT_HOOK
        .get()
        .map_or_else(ProcessMemorySnapshot::default, |hook| hook())
}

pub(crate) fn panic_payload_to_string(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}
