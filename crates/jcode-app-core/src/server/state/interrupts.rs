// Purpose: Register live queues, enqueue interrupts and persist deferred messages for known sessions.
// Invariants: Prefer a registered queue, avoid waiting on a busy agent and replace only matching pending file notices.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/state/interrupts.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/state/interrupts.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_context_tests.rs
// ├── crates/jcode-app-core/src/server/queue_tests.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/state.rs
// └── crates/jcode-app-core/src/server/state/control.rs
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

pub(in crate::server) type SessionInterruptQueues =
    Arc<RwLock<HashMap<String, SoftInterruptQueue>>>;

/// `durable`: keep a copy on disk until the message is delivered.
pub(super) fn enqueue_soft_interrupt(
    session_id: &str,
    queue: &SoftInterruptQueue,
    mut message: SoftInterruptMessage,
    durable: bool,
) -> bool {
    let (source, urgent) = (message.source, message.urgent);
    let content_bytes = message.content.len();
    let content_chars = message.content.chars().count();
    if let Ok(mut pending) = queue.lock() {
        let pending_before = pending.len();
        if durable {
            crate::soft_interrupt_store::add(session_id, &mut message);
        }
        pending.push(message);
        crate::logging::info(&format!(
            "SOFT_INTERRUPT_QUEUE_PUSH source={:?} urgent={} content_bytes={} content_chars={} pending_before={} pending_after={}",
            source,
            urgent,
            content_bytes,
            content_chars,
            pending_before,
            pending.len()
        ));
        drop(pending);
        if matches!(
            source,
            SoftInterruptSource::User | SoftInterruptSource::JarvisUser
        ) {
            crate::wait_registry::notify_user_input(session_id);
        }
        true
    } else {
        crate::logging::warn(&format!(
            "SOFT_INTERRUPT_QUEUE_PUSH_FAILED source={:?} urgent={} content_bytes={} content_chars={} reason=queue_lock_poisoned",
            source, urgent, content_bytes, content_chars
        ));
        false
    }
}

/// Queue a message again, first in line, after its turn did not start. Its copy
/// on disk never left.
pub(in crate::server) fn put_back(queue: &SoftInterruptQueue, message: SoftInterruptMessage) {
    let mut pending = queue
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    pending.insert(0, message);
}

pub(in crate::server) async fn register_session_interrupt_queue(
    queues: &SessionInterruptQueues,
    session_id: &str,
    queue: SoftInterruptQueue,
) {
    let mut guard = queues.write().await;
    guard.insert(session_id.to_string(), queue);
}

pub(in crate::server) async fn remove_session_interrupt_queue(
    queues: &SessionInterruptQueues,
    session_id: &str,
) {
    let mut guard = queues.write().await;
    guard.remove(session_id);
}

pub(in crate::server) async fn queue_soft_interrupt_for_session(
    session_id: &str,
    content: String,
    urgent: bool,
    source: SoftInterruptSource,
    queues: &SessionInterruptQueues,
    sessions: &crate::server::SessionAgents,
) -> bool {
    queue_soft_interrupt_with_images_for_session(
        session_id,
        content,
        Vec::new(),
        urgent,
        source,
        None,
        queues,
        sessions,
    )
    .await
}

/// Rewrite a still-queued file-activity notice in place. Returns `false` once the
/// notice has been delivered (or was never queued live), so the caller queues
/// a fresh one instead.
pub(in crate::server) async fn replace_pending_soft_interrupt(
    session_id: &str,
    previous: &str,
    content: String,
    queues: &SessionInterruptQueues,
) -> bool {
    let Some(queue) = queues.read().await.get(session_id).cloned() else {
        return false;
    };
    let Ok(mut pending) = queue.lock() else {
        return false;
    };
    match pending.iter_mut().find(|message| {
        message.source == SoftInterruptSource::FileActivity && message.content == previous
    }) {
        Some(message) => {
            message.content = content;
            true
        }
        None => false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn queue_soft_interrupt_with_images_for_session(
    session_id: &str,
    content: String,
    images: Vec<(String, String)>,
    urgent: bool,
    source: SoftInterruptSource,
    client_id: Option<String>,
    queues: &SessionInterruptQueues,
    sessions: &crate::server::SessionAgents,
) -> bool {
    let message = SoftInterruptMessage {
        content,
        images,
        urgent,
        source,
        client_id,
    };
    let durable = source != SoftInterruptSource::FileActivity;
    if let Some(queue) = queues.read().await.get(session_id).cloned() {
        return enqueue_soft_interrupt(session_id, &queue, message, durable);
    }

    let queue = {
        let guard = sessions.read().await;
        guard.get(session_id).and_then(|agent| {
            let Ok(agent_guard) = agent.try_lock() else {
                return None;
            };
            Some(agent_guard.soft_interrupt_queue())
        })
    };

    if let Some(queue) = queue {
        register_session_interrupt_queue(queues, session_id, queue.clone()).await;
        enqueue_soft_interrupt(session_id, &queue, message, durable)
    } else {
        let session_exists = {
            let guard = sessions.read().await;
            guard.contains_key(session_id)
        } || crate::session::session_exists(session_id);

        if !session_exists {
            return false;
        }

        // An attach registers its queue and then reads the disk, so while this
        // guard is held the message reaches one of the two.
        let registered = queues.read().await;
        if let Some(queue) = registered.get(session_id) {
            return enqueue_soft_interrupt(session_id, queue, message, durable);
        }
        crate::soft_interrupt_store::append(session_id, message)
            .map(|_| true)
            .unwrap_or_else(|err| {
                crate::logging::warn(&format!(
                    "Failed to persist deferred soft interrupt for session {}: {}",
                    session_id, err
                ));
                false
            })
    }
}
