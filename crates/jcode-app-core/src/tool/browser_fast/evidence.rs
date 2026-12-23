// Purpose: Bound cancellable operations, classify failures and retain recent action results and page evidence.
// Invariants: Honor shutdown before work and evict old evidence before exceeding the rolling result budget.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_fast/evidence.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser_fast/evidence.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/candidates.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/progress.rs
// └── crates/jcode-app-core/src/tool/browser_size_tests.rs
use crate::{process_memory::estimate_json_bytes, tool::ToolContext};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::future::Future;
use std::time::Duration;

#[derive(Debug)]
pub(super) struct HandoffCancelled;
impl std::fmt::Display for HandoffCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handoff cancelled.")
    }
}
impl std::error::Error for HandoffCancelled {}

pub(super) async fn bounded<T>(
    ctx: &ToolContext,
    timeout: Duration,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    let cancel = async {
        match &ctx.graceful_shutdown_signal {
            Some(signal) => signal.notified().await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        biased;
        _ = cancel => Err(HandoffCancelled.into()),
        result = tokio::time::timeout(timeout, future) => result.context("Handoff operation timed out")?,
    }
}

pub(super) fn retain_result(result: Value, trace: &mut [Value]) -> Value {
    let bytes = estimate_json_bytes(&result);
    let omitted = || json!({"omitted":"Result exceeds the per-action or rolling 32000-byte retention budget. Inspect current state with a read-only direct browser action. Do not repeat side effects."});
    if bytes > 16_000 {
        return omitted();
    }
    let mut retained: usize = trace
        .iter()
        .filter_map(|entry| entry.get("result"))
        .map(estimate_json_bytes)
        .sum();
    for entry in trace {
        if retained + bytes <= 32_000 {
            break;
        }
        if let Some(old) = entry.get_mut("result") {
            let old_size = estimate_json_bytes(old);
            let marker = json!({"omitted":"Older result evicted. Inspect read-only state. Do not repeat side effects."});
            let marker_size = estimate_json_bytes(&marker);
            if old_size > marker_size {
                retained -= old_size - marker_size;
                *old = marker;
            }
        }
    }
    result
}

pub(super) fn action_failed(value: &Value) -> bool {
    value["ok"] == false
        || value["success"] == false
        || value.get("error").is_some_and(|e| !e.is_null())
        || value["success"]
            .as_u64()
            .zip(value["total"].as_u64())
            .is_some_and(|(success, total)| success < total)
        || value["results"]
            .as_array()
            .is_some_and(|results| results.iter().any(action_failed))
}

pub(super) fn transition_disconnect(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}").to_lowercase();
    text.contains("receiving end does not exist")
        || text.contains("message port closed")
        || text.contains("frame was removed")
        || text.contains("execution context was destroyed")
}

// Keep evidence from previous pages as well as action results. A research task must
// not forget everything it read when it follows its next link. Old entries retain
// action/status summaries even when their larger evidence has aged out of context.
pub(super) fn task_history(trace: &[Value]) -> Vec<Value> {
    let mut remaining = 20_000usize;
    let mut history = Vec::new();
    for entry in trace.iter().rev() {
        let mut item = json!({"step":entry["step"],"action":entry["action"],"label":entry["label"],"status":entry["status"]});
        for key in ["result", "after", "before"] {
            if let Some(value) = entry.get(key) {
                let size = estimate_json_bytes(value);
                if size <= remaining {
                    item[key] = value.clone();
                    remaining -= size;
                } else {
                    item[key] = json!({"omitted":"Older or oversized task evidence omitted from model context. Do not repeat side effects to recover it."});
                }
            }
        }
        history.push(item);
    }
    history.reverse();
    history
}

pub(super) fn page_evidence(page: &Value) -> Value {
    json!({"url":page["url"],"title":page["title"],"text":page["text"].as_str().unwrap_or("").chars().take(2000).collect::<String>()})
}
