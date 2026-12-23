// Purpose: Spawn tasks that hold a runtime activity reservation until they finish.
// Invariants: Reserve before the first poll and return None when admission is refused.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_activity/spawning.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/runtime_activity/spawning.rs
// └── crates/jcode-base/src/runtime_activity.rs
use super::{ActivityGate, current_session, global};

impl ActivityGate {
    #[track_caller]
    pub fn spawn<F>(&self, future: F) -> Option<tokio::task::JoinHandle<F::Output>>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.spawn_owned(current_session(), future)
    }

    #[track_caller]
    pub fn spawn_session<F>(
        &self,
        session: &str,
        future: F,
    ) -> Option<tokio::task::JoinHandle<F::Output>>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.spawn_owned(Some(session.to_owned()), future)
    }

    #[track_caller]
    fn spawn_owned<F>(
        &self,
        session: Option<String>,
        future: F,
    ) -> Option<tokio::task::JoinHandle<F::Output>>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let reserved = match self.try_enter_owned(session) {
            Ok(reserved) => reserved,
            Err(error) => {
                jcode_logging::debug(&format!("Runtime activity spawn rejected: {error}"));
                return None;
            }
        };
        Some(tokio::spawn(reserved.scope(future)))
    }
}

/// Reserve synchronously before the first poll, inheriting ownership into
/// detached callbacks. Tasks without a known owner remain globally blocking.
#[track_caller]
pub fn spawn<F>(future: F) -> Option<tokio::task::JoinHandle<F::Output>>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    global().spawn(future)
}

#[track_caller]
pub fn spawn_session<F>(session: &str, future: F) -> Option<tokio::task::JoinHandle<F::Output>>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    global().spawn_session(session, future)
}
