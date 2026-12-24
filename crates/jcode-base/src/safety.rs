// Purpose: Classify ambient actions, queue permission requests, persist decisions and summarize action history.
// Invariants: Notify only after persisting requests, reject malformed state during mutations and commit decision history before queue removal.
// Outbound module/file tree:
// crates/jcode-base/src/safety.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/safety/tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: registered [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/safety.rs
// ├── crates/jcode-app-core/src/ambient/prompt/observations.rs
// ├── crates/jcode-app-core/src/ambient/runner.rs
// ├── crates/jcode-app-core/src/ambient/runner_projection.rs
// ├── crates/jcode-app-core/src/channel.rs
// ├── crates/jcode-app-core/src/channel/discord.rs
// ├── crates/jcode-app-core/src/channel/telegram.rs
// ├── crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-app-core/src/notifications/dispatch.rs
// ├── crates/jcode-app-core/src/notifications_tests.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/tool/ambient.rs
// ├── crates/jcode-app-core/src/tool/ambient/permission.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/safety/tests.rs
// ├── crates/jcode-tui-permissions/src/driver.rs
// ├── crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui-permissions/src/render.rs
// └── src/cli/startup.rs
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

use crate::storage;

/// Hook invoked to deliver a permission-request notification.
///
/// Args: `(action, description, request_id)`.
type PermissionNotifier = fn(&str, &str, &str);

static PERMISSION_NOTIFIER: OnceLock<PermissionNotifier> = OnceLock::new();

/// Register the permission-request notification dispatcher.
///
/// This inverts the historical `safety -> notifications` dependency: the
/// `notifications` layer (which already depends on `safety` types like
/// [`AmbientTranscript`]) registers its dispatcher here at startup, so
/// `safety` no longer needs to construct a `NotificationDispatcher`.
pub fn register_permission_notifier(notifier: PermissionNotifier) {
    let _ = PERMISSION_NOTIFIER.set(notifier);
}

fn dispatch_permission_notification(action: &str, description: &str, request_id: &str) {
    if let Some(notifier) = PERMISSION_NOTIFIER.get() {
        notifier(action, description, request_id);
    }
}

// ---------------------------------------------------------------------------
// Action classification
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionTier {
    AutoAllowed,
    RequiresPermission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    Low,
    Normal,
    High,
}

// ---------------------------------------------------------------------------
// Permission request / result / decision
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: String,
    pub action: String,
    pub description: String,
    pub rationale: String,
    pub urgency: Urgency,
    pub wait: bool,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PermissionResult {
    Approved { message: Option<String> },
    Denied { reason: Option<String> },
    Queued { request_id: String },
    Timeout,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub request_id: String,
    pub approved: bool,
    pub decided_at: DateTime<Utc>,
    pub decided_via: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

// ---------------------------------------------------------------------------
// Action log / transcript
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionLog {
    pub action_type: String,
    pub description: String,
    pub tier: ActionTier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptStatus {
    Complete,
    Interrupted,
    Incomplete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientTranscript {
    pub session_id: String,
    pub started_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    pub status: TranscriptStatus,
    pub provider: String,
    pub model: String,
    pub actions: Vec<ActionLog>,
    pub pending_permissions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub compactions: u32,
    pub memories_modified: u32,
    /// Full conversation transcript (markdown) for email notifications
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
}

// ---------------------------------------------------------------------------
// Tier-1 (auto-allowed) action names
// ---------------------------------------------------------------------------

const AUTO_ALLOWED: &[&str] = &[
    "read",
    "glob",
    "grep",
    "ls",
    "memory",
    "todo",
    "todowrite",
    "todoread",
    "conversation_search",
    "session_search",
    "codesearch",
];

// ---------------------------------------------------------------------------
// SafetySystem
// ---------------------------------------------------------------------------

pub struct SafetySystem {
    actions: Mutex<Vec<ActionLog>>,
}

impl SafetySystem {
    pub fn new() -> Self {
        SafetySystem {
            actions: Mutex::new(Vec::new()),
        }
    }

    /// Classify an action name into a tier.
    pub fn classify(&self, action: &str) -> ActionTier {
        let lower = action.to_lowercase();
        if AUTO_ALLOWED.iter().any(|&a| a == lower) {
            ActionTier::AutoAllowed
        } else {
            ActionTier::RequiresPermission
        }
    }

    /// Submit a permission request. Returns `Queued` with the request id.
    pub fn request_permission(&self, request: PermissionRequest) -> Result<PermissionResult> {
        let request_id = request.id.clone();
        let action = request.action.clone();
        let description = request.description.clone();
        {
            let (_lock, mut queue) = locked_queue()?;
            queue.push(request);
            persist_queue(&queue)?;
        }
        // Send high-priority notification for permission request via the
        // registered dispatcher (inverts the safety -> notifications edge).
        dispatch_permission_notification(&action, &description, &request_id);
        Ok(PermissionResult::Queued { request_id })
    }

    /// Expire pending permission requests that can no longer be serviced
    /// because their originating session is no longer active.
    pub fn expire_dead_session_requests(&self, via: &str) -> Result<Vec<String>> {
        expire_stale_permissions_via_file(via)
    }

    /// Record a user decision (approve / deny) for a pending request.
    pub fn record_decision(
        &self,
        request_id: &str,
        approved: bool,
        via: &str,
        message: Option<String>,
    ) -> Result<()> {
        record_permission_via_file(request_id, approved, via, message)
    }

    /// Return all pending permission requests.
    pub fn pending_requests(&self) -> Vec<PermissionRequest> {
        queue_path()
            .and_then(|path| read_entries(&path))
            .unwrap_or_else(|error| {
                crate::logging::warn(&format!("Failed to read pending permissions: {error:#}"));
                Vec::new()
            })
    }

    /// Append an action to the in-memory log.
    pub fn log_action(&self, log: ActionLog) {
        if let Ok(mut actions) = self.actions.lock() {
            actions.push(log);
        }
    }

    /// Generate a human-readable summary of logged actions.
    pub fn generate_summary(&self) -> String {
        let actions = self.actions.lock().map(|a| a.clone()).unwrap_or_default();
        let pending = self.pending_requests();

        let mut lines: Vec<String> = Vec::new();

        if actions.is_empty() && pending.is_empty() {
            return "No actions recorded.".to_string();
        }

        // Separate auto vs permission-required
        let auto: Vec<&ActionLog> = actions
            .iter()
            .filter(|a| a.tier == ActionTier::AutoAllowed)
            .collect();
        let perm: Vec<&ActionLog> = actions
            .iter()
            .filter(|a| a.tier == ActionTier::RequiresPermission)
            .collect();

        if !auto.is_empty() {
            lines.push("Done (auto-allowed):".to_string());
            for a in &auto {
                lines.push(format!("- {} — {}", a.action_type, a.description));
            }
        }

        if !perm.is_empty() {
            lines.push(String::new());
            lines.push("Done (with permission):".to_string());
            for a in &perm {
                lines.push(format!("- {} — {}", a.action_type, a.description));
            }
        }

        if !pending.is_empty() {
            lines.push(String::new());
            lines.push("Needs your review:".to_string());
            for r in &pending {
                lines.push(format!(
                    "- [{:?}] {} — {}",
                    r.urgency, r.action, r.description
                ));
            }
        }

        lines.join("\n")
    }

    /// Persist a transcript to ~/.jcode/ambient/transcripts/{timestamp}.json
    pub fn save_transcript(&self, transcript: &AmbientTranscript) -> Result<()> {
        let dir = storage::jcode_dir()?.join("ambient").join("transcripts");
        storage::ensure_dir(&dir)?;

        let filename = transcript.started_at.format("%Y-%m-%d-%H%M%S").to_string();
        let path = dir.join(format!("{}.json", filename));
        storage::write_json(&path, transcript)
    }
}

impl Default for SafetySystem {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Persistence helpers
// ---------------------------------------------------------------------------

fn queue_path() -> Result<std::path::PathBuf> {
    Ok(storage::jcode_dir()?.join("safety").join("queue.json"))
}

fn history_path() -> Result<std::path::PathBuf> {
    Ok(storage::jcode_dir()?.join("safety").join("history.json"))
}

// All writers (including other processes) must read the latest queue under the same lock.
fn locked_queue() -> Result<(std::fs::File, Vec<PermissionRequest>)> {
    let path = queue_path()?;
    if let Some(parent) = path.parent() {
        storage::ensure_dir(parent)?;
    }
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok((lock, read_entries(&path)?))
}

fn persist_queue(queue: &[PermissionRequest]) -> Result<()> {
    let path = queue_path()?;
    storage::write_json(&path, queue)
}

// A stale backup must not replace a malformed queue or history during a mutation.
fn read_entries<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Result<Vec<T>> {
    match std::fs::read(path) {
        Ok(data) => {
            serde_json::from_slice(&data).with_context(|| format!("Reading {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("Reading {}", path.display())),
    }
}

// Commit history first. A retry after a failed queue write only needs to finish removal.
fn persist_decisions(queue: &[PermissionRequest], history: &[Decision]) -> Result<()> {
    storage::write_json(&history_path()?, history)?;
    persist_queue(queue)
}

/// Record a permission decision by directly manipulating the queue/history JSON files.
/// Used by the IMAP reply poller which doesn't have access to the live SafetySystem instance.
pub fn record_permission_via_file(
    request_id: &str,
    approved: bool,
    via: &str,
    message: Option<String>,
) -> Result<()> {
    let (_lock, mut queue) = locked_queue()?;
    queue.retain(|r| r.id != request_id);
    let mut history: Vec<Decision> = read_entries(&history_path()?)?;
    if let Some(previous) = history.iter().find(|d| d.request_id == request_id) {
        anyhow::ensure!(
            previous.approved == approved,
            "Conflicting decision for {request_id}"
        );
        return persist_queue(&queue);
    }
    history.push(Decision {
        request_id: request_id.to_string(),
        approved,
        decided_at: Utc::now(),
        decided_via: via.to_string(),
        message,
    });
    persist_decisions(&queue, &history)
}

/// Expire stale permission requests directly via queue/history files.
/// Used by processes that don't hold the live SafetySystem instance.
pub fn expire_stale_permissions_via_file(via: &str) -> Result<Vec<String>> {
    let (_lock, mut queue) = locked_queue()?;
    let mut expired: Vec<(String, String)> = Vec::new();
    queue.retain(|req| {
        if let Some(reason) = stale_request_reason(req) {
            expired.push((req.id.clone(), reason));
            false
        } else {
            true
        }
    });
    if expired.is_empty() {
        return Ok(Vec::new());
    }

    let mut history: Vec<Decision> = read_entries(&history_path()?)?;
    for (request_id, reason) in &expired {
        if history.iter().any(|d| &d.request_id == request_id) {
            continue;
        }
        history.push(Decision {
            request_id: request_id.clone(),
            approved: false,
            decided_at: Utc::now(),
            decided_via: via.to_string(),
            message: Some(format!(
                "Expired automatically: {}. Original agent is no longer active.",
                reason
            )),
        });
    }
    persist_decisions(&queue, &history)?;

    Ok(expired.into_iter().map(|(id, _)| id).collect())
}

fn stale_request_reason(request: &PermissionRequest) -> Option<String> {
    let session_id = request_session_id(request)?;
    let mut session = match crate::session::Session::load(&session_id) {
        Ok(s) => s,
        Err(_) => return Some(format!("owner session '{}' was not found", session_id)),
    };

    // Refresh crash status based on PID if needed.
    if session.detect_crash() {
        let _ = session.save();
    }

    if session.status == crate::session::SessionStatus::Active {
        None
    } else {
        Some(format!(
            "owner session '{}' is {}",
            session_id,
            session.status.display()
        ))
    }
}

fn request_session_id(request: &PermissionRequest) -> Option<String> {
    let context = request.context.as_ref()?;

    context
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            context
                .get("requester")
                .and_then(|r| r.get("session_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
}

// ---------------------------------------------------------------------------
// ID generation helper
// ---------------------------------------------------------------------------

/// Generate a unique permission request id: `req_{timestamp}_{random}`
pub fn new_request_id() -> String {
    crate::id::new_id("req")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
