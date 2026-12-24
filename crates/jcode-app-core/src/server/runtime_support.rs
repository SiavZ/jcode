// Purpose: Pin the launch executable and measure calling-thread CPU time.
// Invariants: Return zero when CPU time is unavailable.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-sys/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/lifecycle.rs
/// Pin this process's executable before asynchronous provider initialization.
/// Repeated calls return the same launch target, even after an install moves
/// the channel link. Binary entry points should call this before startup work.
pub fn pin_running_binary() -> Option<std::path::PathBuf> {
    super::util::running_server_binary()
}

/// Calling-thread CPU milliseconds, excluding time spent waiting.
pub(crate) fn thread_cpu_ms() -> f64 {
    #[cfg(unix)]
    {
        if let Ok(cpu) = jcode_sys::thread_cpu_time() {
            return cpu.as_secs_f64() * 1000.0;
        }
    }
    0.0
}
