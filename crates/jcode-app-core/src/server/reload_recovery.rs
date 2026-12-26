// Purpose: Store, inspect, deliver and collect per-session reload recovery records.
// Invariants: Reading a pending directive does not consume it and every record change goes through recovery_turns.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_actions_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery_replays.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/daemon_stop.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns_tests.rs
// ├── crates/jcode-app-core/src/server/reload_shutdown_intent_tests.rs
// ├── crates/jcode-app-core/src/server/reload_snapshots.rs
// ├── crates/jcode-app-core/src/server/reload_tests.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/swarm/restart_notice.rs
// └── crates/jcode-app-core/src/server/swarm_owner_tests.rs
use crate::tool::selfdev::ReloadRecoveryDirective;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

#[path = "reload_recovery_turns.rs"]
pub(super) mod recovery_turns;
#[path = "reload_recovery_shutdown.rs"]
pub(super) mod shutdown;

const PENDING_RECORD_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReloadRecoveryRole {
    Initiator,
    InterruptedPeer,
    Headless,
}

impl ReloadRecoveryRole {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Initiator => "initiator",
            Self::InterruptedPeer => "interrupted_peer",
            Self::Headless => "headless",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReloadRecoveryStatus {
    Pending,
    Delivered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReloadRecoveryRecord {
    pub reload_id: String,
    pub session_id: String,
    pub role: ReloadRecoveryRole,
    pub status: ReloadRecoveryStatus,
    pub directive: ReloadRecoveryDirective,
    pub reason: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<String>,
    /// Nothing may continue this cut any more: a continuation ran to its end
    /// or was stopped, or another message took its place.
    #[serde(default)]
    pub finished: bool,
    /// Kept for the clients of the daemon that finished it, one daemon long.
    #[serde(default)]
    pub from_previous_daemon: bool,
}

impl ReloadRecoveryRecord {
    /// Whether the reminder asks for this continuation. A terminal may put its
    /// own retry text in front, also on the first one this daemon accepts.
    fn is_continued_by(&self, reminder: &str) -> bool {
        let text = &self.directive.continuation_message;
        recovery_turns::cut::find(reminder, text).is_some_and(|found| {
            found.id.is_none()
                || recovery_turns::cut::id(text).is_none()
                || found.id == recovery_turns::cut::id(text)
        })
    }

    /// What to tell a client whose turn was cut but whose continuation another
    /// client or the daemon already runs or ran: ask for it, and get its end.
    pub(super) fn accepted_answer(&self) -> Option<ReloadRecoveryDirective> {
        (self.directive.accepted
            && (self.finished || crate::turn_cancel_registry::has_active_turn(&self.session_id)))
        .then(|| self.directive.clone())
    }

    fn is_pending(&self) -> bool {
        self.status == ReloadRecoveryStatus::Pending
    }

    /// Its session was closed, and no later turn saved its input since.
    fn is_closed(&self) -> bool {
        self.finished && self.reason == recovery_turns::SESSION_CLOSED
    }

    /// A reload's continuation is still owed after another message ran.
    fn is_pending_reload(&self) -> bool {
        self.is_pending() && self.reason != shutdown::SHUTDOWN_REASON
    }
}

fn interrupted_text() -> String {
    crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
}

fn write_record(record: &ReloadRecoveryRecord) -> Result<()> {
    let path = path_for_session(&record.session_id)?;
    crate::util::run_blocking_io(|| crate::storage::write_json(&path, record))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct GarbageCollectionStats {
    pub removed: usize,
    pub retained: usize,
    pub errors: usize,
}

fn sanitize_session_id(session_id: &str) -> String {
    session_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn recovery_dir() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("reload-recovery"))
}

pub(super) fn path_for_session(session_id: &str) -> Result<PathBuf> {
    Ok(recovery_dir()?.join(format!("{}.json", sanitize_session_id(session_id))))
}

fn remove_record_files(path: &std::path::Path) -> Result<()> {
    for candidate in [path.to_path_buf(), path.with_extension("bak")] {
        match std::fs::remove_file(&candidate) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }

    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn pending_record_is_expired(record: &ReloadRecoveryRecord, now: SystemTime) -> Option<bool> {
    let created_at = chrono::DateTime::parse_from_rfc3339(&record.created_at).ok()?;
    let created_at = SystemTime::from(created_at.with_timezone(&chrono::Utc));
    Some(
        now.duration_since(created_at)
            .map(|age| age >= PENDING_RECORD_MAX_AGE)
            .unwrap_or(false),
    )
}

fn file_is_expired(path: &std::path::Path, now: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .map(|age| age >= PENDING_RECORD_MAX_AGE)
        .unwrap_or(false)
}

/// Removes consumed records and pending/corrupt records too old to be useful.
///
/// This is run synchronously before the server starts accepting clients, so it
/// cannot race in-process recovery writes. A record path is unique per session,
/// which also bounds repeated reloads for active sessions between sweeps.
pub(super) fn collect_garbage() -> Result<GarbageCollectionStats> {
    collect_garbage_at(SystemTime::now())
}

fn collect_garbage_at(now: SystemTime) -> Result<GarbageCollectionStats> {
    let dir = recovery_dir()?;
    if !dir.exists() {
        return Ok(GarbageCollectionStats::default());
    }

    let mut stats = GarbageCollectionStats::default();
    for entry in std::fs::read_dir(&dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                stats.errors += 1;
                continue;
            }
        };
        let path = entry.path();
        let extension = path.extension().and_then(|extension| extension.to_str());
        if extension == Some("bak") {
            let primary = path.with_extension("json");
            if !primary.exists() && file_is_expired(&path, now) {
                match std::fs::remove_file(&path) {
                    Ok(()) => stats.removed += 1,
                    Err(error) => {
                        stats.errors += 1;
                        crate::logging::warn(&format!(
                            "reload recovery store: failed to collect orphan backup {}: {}",
                            path.display(),
                            error
                        ));
                    }
                }
            }
            continue;
        }
        if extension != Some("json") {
            continue;
        }

        let should_remove = match crate::storage::read_json::<ReloadRecoveryRecord>(&path) {
            // The transcript still ends in the cut turn: without this record
            // History would offer that turn again.
            // shortcut: also kept for a session nobody opens again, collect it with the session if these pile up
            Ok(record) if record.is_closed() => false,
            // A client may still hold this continuation from before the
            // restart. Refuse it for one more daemon.
            Ok(mut record) if record.finished && !record.from_previous_daemon => {
                record.from_previous_daemon = true;
                crate::storage::write_json(&path, &record).is_err()
            }
            Ok(record) => {
                !record.is_pending()
                    || pending_record_is_expired(&record, now)
                        .unwrap_or_else(|| file_is_expired(&path, now))
            }
            Err(_) => file_is_expired(&path, now),
        };
        if !should_remove {
            stats.retained += 1;
            continue;
        }

        match remove_record_files(&path) {
            Ok(()) => stats.removed += 1,
            Err(error) => {
                stats.errors += 1;
                crate::logging::warn(&format!(
                    "reload recovery store: failed to collect {}: {}",
                    path.display(),
                    error
                ));
            }
        }
    }
    Ok(stats)
}

pub(super) fn persist_intent(
    reload_id: &str,
    session_id: &str,
    role: ReloadRecoveryRole,
    directive: ReloadRecoveryDirective,
    reason: impl Into<String>,
) -> Result<()> {
    let role_label = role.as_str();
    let record = ReloadRecoveryRecord {
        reload_id: reload_id.to_string(),
        session_id: session_id.to_string(),
        role,
        status: ReloadRecoveryStatus::Pending,
        directive,
        reason: reason.into(),
        created_at: chrono::Utc::now().to_rfc3339(),
        delivered_at: None,
        finished: false,
        from_previous_daemon: false,
    };
    recovery_turns::replace_record(record)?;
    crate::logging::info(&format!(
        "reload recovery store: persisted intent reload_id={} session={} role={}",
        reload_id, session_id, role_label,
    ));
    Ok(())
}

pub(super) fn peek_for_session(session_id: &str) -> Result<Option<ReloadRecoveryRecord>> {
    let path = path_for_session(session_id)?;
    // Recovery is read on connection tasks: a stalled file must not hold a worker.
    crate::util::run_blocking_io(|| {
        if !path.exists() {
            return Ok(None);
        }
        crate::storage::read_json(&path).map(Some)
    })
}

/// A finished continuation the running daemon only inherited says nothing
/// about a turn that was cut later. Drop it before that one is offered.
pub(super) fn forget_inherited(session_id: &str) {
    if let Err(error) = path_for_session(session_id)
        .and_then(|path| crate::util::run_blocking_io(|| remove_record_files(&path)))
    {
        crate::logging::warn(&format!(
            "Stale recovery record left for {session_id}: {error:#}"
        ));
    }
}

pub(super) fn has_pending_for_session(session_id: &str) -> bool {
    match peek_for_session(session_id) {
        Ok(record) => record.is_some_and(|record| record.is_pending()),
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot read pending reload intent for {session_id}: {error}"
            ));
            false
        }
    }
}

/// Return the pending recovery directive for inclusion in a bootstrap/history
/// payload without consuming it.
///
/// A History frame can be lost if the client disconnects or re-execs after the
/// server writes the payload but before the TUI queues/sends the hidden
/// continuation. Therefore History generation must not mark the durable intent
/// delivered. Delivery is recorded only when the replacement server accepts the
/// matching continuation message.
pub(super) fn pending_directive_for_session(
    session_id: &str,
) -> Result<Option<ReloadRecoveryDirective>> {
    let Some(record) = peek_for_session(session_id)? else {
        return Ok(None);
    };
    if !record.is_pending() {
        super::reload_trace::record_value(
            &record.reload_id,
            "intent_peek_skipped",
            serde_json::json!({
                "session_id": session_id,
                "status": format!("{:?}", record.status),
            }),
        );
        crate::logging::info(&format!(
            "reload recovery store: skipping non-pending intent session={} reload_id={} status={:?}",
            session_id, record.reload_id, record.status
        ));
        return Ok(None);
    }

    let directive = record.directive.clone();
    super::reload_trace::record_value(
        &record.reload_id,
        "intent_attached_to_history",
        serde_json::json!({
            "session_id": session_id,
            "role": record.role.as_str(),
        }),
    );
    crate::logging::info(&format!(
        "reload recovery store: attached pending intent reload_id={} session={} role={} without marking delivered",
        record.reload_id,
        session_id,
        record.role.as_str()
    ));
    Ok(Some(directive))
}

#[cfg(test)]
#[path = "reload_recovery_tests.rs"]
mod tests;
