// Purpose: Read gateway configuration and record that this process hosts gateway agents.
// Invariants: Treat a non-Unicode setting as absent and log it. The process mark is never cleared.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/gateway_process.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/gateway_process.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// └── crates/jcode-app-core/src/serverless_runtime/account_verifier.rs

/// Missing optional configuration is normal, invalid Unicode is a configuration error.
pub(super) fn optional_env(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            crate::logging::warn(&format!(
                "Invalid serverless configuration {key}: value is not Unicode"
            ));
            None
        }
    }
}

static AGENT_GATEWAY_PROCESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Record that this process hosts gateway agent loops. Such agents have no
/// local jcode server, so daemon-backed tools must say so instead of telling
/// the model to start a server it can never reach.
pub fn mark_agent_gateway_process() {
    AGENT_GATEWAY_PROCESS.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// True inside the serverless agent gateway process.
pub fn is_agent_gateway_process() -> bool {
    AGENT_GATEWAY_PROCESS.load(std::sync::atomic::Ordering::SeqCst)
}
