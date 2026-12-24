// Purpose: Initialize the shared file logger, start the watchdog and schedule stale log cleanup.
// Invariants: Release the logger mutex before starting monitoring and schedule cleanup at most once per process.
// Outbound module/file tree:
// crates/jcode-logging/src/lib.rs
// ├── crates/jcode-logging/src/context.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-logging/src/watchdog.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-logging/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/power_inhibit/windows.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/runtime_activity/spawning.rs
// ├── crates/jcode-logging/tests/watchdog_idle_probe.rs
// ├── crates/jcode-logging/tests/watchdog_stall_probe.rs
// ├── crates/jcode-provider-anthropic/src/cache_markers.rs
// ├── crates/jcode-provider-anthropic/src/history_repair.rs
// ├── crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/repair_cow_tests.rs
// ├── crates/jcode-provider-anthropic/src/tool_results.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-core/src/chat_tool_calls.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/fingerprint_tests.rs
// ├── crates/jcode-provider-core/src/request_compression.rs
// ├── crates/jcode-provider-core/src/ws_deflate/stream.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-openai/src/stream/events.rs
// ├── crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-provider-openai/src/stream/output.rs
// ├── crates/jcode-provider-openai/src/stream/tools.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// ├── crates/jcode-provider-openrouter/src/request/tool_outputs.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── crates/jcode-sdk/src/cloud/timing.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux/compositor.rs
// ├── crates/jcode-setup-hints/src/linux/desktop.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/private_file.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-todo-policy/src/store/files.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui-visual-debug/src/lib.rs
// ├── crates/jcode-tui-visual-debug/src/normalize.rs
// └── crates/jcode-tui/src/tui/app/onboarding_repair.rs
//! Logging infrastructure for jcode
//!
//! Logs to ~/.jcode/logs/ with automatic rotation
//!
//! Supports thread-local context for server, session, provider, and model info.
#![deny(unsafe_code)]

mod context;
mod events;
mod sink;
pub use context::{
    LogContext, current_context_snapshot, current_session, set_provider_info, set_server,
    set_session,
};
pub use events::{
    LogLevel, auth_event, event, event_debug, event_error, event_info, event_rate_limited,
    event_warn,
};
use sink::LOGGER;
pub use sink::{
    Logger, cleanup_old_logs, crash, debug, error, info, log_path, tool_call, truncate_for_log,
    warn,
};
pub mod watchdog;

use std::sync::atomic::{AtomicBool, Ordering};

static CLEANUP_STARTED: AtomicBool = AtomicBool::new(false);

/// Initialize the logger (call once at startup)
pub fn init() {
    let mut guard = match LOGGER.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.is_none() {
        *guard = Logger::new();
    }
    drop(guard);

    // Prune stale daily log files once per process, off the startup path so
    // disk I/O never blocks launch. cleanup_old_logs is scoped to our own
    // `jcode-*.log` files, so it is safe to run unconditionally.
    // Detect silent hangs in long sessions: without this a freeze leaves the
    // log simply stopping, with no phase or thread-state evidence.
    watchdog::start();

    if !CLEANUP_STARTED.swap(true, Ordering::SeqCst) {
        std::thread::Builder::new()
            .name("jcode-log-cleanup".to_string())
            .spawn(cleanup_old_logs)
            .ok();
    }
}
