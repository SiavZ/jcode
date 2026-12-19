// Purpose: Track server, session, provider and model context for Tokio tasks and threads.
// Invariants: Prefer task context and evict stale entries when the task map reaches its limit.
// Outbound module/file tree:
// crates/jcode-logging/src/context.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-logging/src/context.rs
// ├── crates/jcode-logging/src/lib.rs
// └── crates/jcode-logging/src/sink.rs
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static TASK_LOG_CONTEXTS: OnceLock<Mutex<HashMap<String, TaskLogContext>>> = OnceLock::new();

/// Thread-local logging context
#[derive(Default, Clone)]
pub struct LogContext {
    pub server: Option<String>,
    pub session: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
}

thread_local! {
    static LOG_CONTEXT: RefCell<LogContext> = RefCell::new(LogContext::default());
}

/// Update just the session in the current context
pub fn set_session(session: &str) {
    if with_task_context_mut(|ctx| {
        ctx.session = Some(session.to_string());
    }) {
        return;
    }

    LOG_CONTEXT.with(|c| {
        c.borrow_mut().session = Some(session.to_string());
    });
}

/// Update just the server in the current context
pub fn set_server(server: &str) {
    if with_task_context_mut(|ctx| {
        ctx.server = Some(server.to_string());
    }) {
        return;
    }

    LOG_CONTEXT.with(|c| {
        c.borrow_mut().server = Some(server.to_string());
    });
}

/// Update provider and model in the current context
pub fn set_provider_info(provider: &str, model: &str) {
    if with_task_context_mut(|ctx| {
        ctx.provider = Some(provider.to_string());
        ctx.model = Some(model.to_string());
    }) {
        return;
    }

    LOG_CONTEXT.with(|c| {
        let mut ctx = c.borrow_mut();
        ctx.provider = Some(provider.to_string());
        ctx.model = Some(model.to_string());
    });
}

/// Get the current context as a prefix string
pub(super) fn context_prefix() -> String {
    if let Some(task_ctx) = task_context_snapshot() {
        return context_prefix_for(&task_ctx);
    }

    LOG_CONTEXT.with(|c| context_prefix_for(&c.borrow()))
}

fn current_task_id() -> Option<String> {
    tokio::task::try_id().map(|id| id.to_string())
}

fn with_task_context_mut(update: impl FnOnce(&mut LogContext)) -> bool {
    let Some(task_id) = current_task_id() else {
        return false;
    };

    let store = TASK_LOG_CONTEXTS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut contexts) = store.lock() {
        if contexts.len() >= MAX_TASK_LOG_CONTEXTS && !contexts.contains_key(&task_id) {
            evict_stale_task_contexts(&mut contexts);
        }
        let entry = contexts.entry(task_id).or_insert_with(|| TaskLogContext {
            context: LogContext::default(),
            last_used: Instant::now(),
        });
        entry.last_used = Instant::now();
        update(&mut entry.context);
        true
    } else {
        false
    }
}

/// Per-task log contexts are keyed by tokio task id. Task ids are never
/// reused and nothing observes task exit, so every finished turn task used to
/// leave its context behind for the server's lifetime. Bound the map and drop
/// the least recently used half when it fills.
const MAX_TASK_LOG_CONTEXTS: usize = 1024;

struct TaskLogContext {
    context: LogContext,
    last_used: Instant,
}

fn evict_stale_task_contexts(contexts: &mut HashMap<String, TaskLogContext>) {
    let mut ages: Vec<Instant> = contexts.values().map(|entry| entry.last_used).collect();
    ages.sort_unstable();
    let cutoff = ages[ages.len() / 2];
    contexts.retain(|_, entry| entry.last_used > cutoff);
}

fn task_context_snapshot() -> Option<LogContext> {
    let task_id = current_task_id()?;
    let store = TASK_LOG_CONTEXTS.get()?;
    let Ok(mut contexts) = store.lock() else {
        eprintln!("jcode task log context lock poisoned, using thread context");
        return None;
    };
    let entry = contexts.get_mut(&task_id)?;
    entry.last_used = Instant::now();
    Some(entry.context.clone())
}

/// Snapshot the current logging context for diagnostics that need stable,
/// session-scoped in-memory keys in addition to the rendered log prefix.
pub fn current_context_snapshot() -> LogContext {
    task_context_snapshot().unwrap_or_else(|| LOG_CONTEXT.with(|c| c.borrow().clone()))
}

fn context_prefix_for(ctx: &LogContext) -> String {
    let mut parts = Vec::new();

    if let Some(ref server) = ctx.server {
        parts.push(format!("srv:{}", server));
    }
    if let Some(ref session) = ctx.session {
        // Truncate session name if too long
        let short = if session.len() > 20 {
            &session[..20]
        } else {
            session
        };
        parts.push(format!("ses:{}", short));
    }
    if let Some(ref provider) = ctx.provider {
        parts.push(format!("prv:{}", provider));
    }
    if let Some(ref model) = ctx.model {
        // Just use first part of model name
        let short = model.split('-').next().unwrap_or(model);
        parts.push(format!("mod:{}", short));
    }

    if parts.is_empty() {
        String::new()
    } else {
        format!("[{}] ", parts.join("|"))
    }
}

/// Get the session ID from the current logging context (thread-local or task-local).
pub fn current_session() -> Option<String> {
    if let Some(ctx) = task_context_snapshot() {
        return ctx.session;
    }
    LOG_CONTEXT.with(|c| c.borrow().session.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn evicting_task_contexts_keeps_most_recent_half() {
        let base = Instant::now();
        let mut contexts: HashMap<String, TaskLogContext> = (0..10)
            .map(|i| {
                (
                    i.to_string(),
                    TaskLogContext {
                        context: LogContext::default(),
                        last_used: base + Duration::from_millis(i),
                    },
                )
            })
            .collect();
        evict_stale_task_contexts(&mut contexts);
        assert!(contexts.len() < 10 && !contexts.is_empty());
        assert!(contexts.contains_key("9"));
        assert!(!contexts.contains_key("0"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn finished_task_contexts_do_not_accumulate() {
        for i in 0..(MAX_TASK_LOG_CONTEXTS * 3) {
            tokio::spawn(async move { set_session(&format!("s{i}")) })
                .await
                .unwrap();
        }
        let len = TASK_LOG_CONTEXTS.get().unwrap().lock().unwrap().len();
        assert!(len <= MAX_TASK_LOG_CONTEXTS, "{len}");
    }
}
