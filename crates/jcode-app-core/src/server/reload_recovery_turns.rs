// Purpose: Tie the recovery record of a session to its running turn, and decide which continuation may still run.
// Invariants: A record is delivered only after the turn saved its input, and a continuation that ran to its end or was stopped never runs again. A close is known until a later turn saved its input.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns_tests.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// └── crates/jcode-app-core/src/server/reload_recovery_turns_tests.rs
use super::*;
use crate::protocol::TurnIdentity;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

pub(in crate::server) const SUPERSEDED: &str = "superseded_by_message";
pub(super) const TRANSCRIPT_REPLACED: &str = "transcript_replaced";
pub(super) const SESSION_CLOSED: &str = "session_closed";

/// What the running turn of a session means for its recovery record.
struct RecoveryTurn {
    identity: TurnIdentity,
    /// No client prompt started this work.
    automatic: bool,
    /// The cut this turn continues, so a second cut is known as the same work.
    cut: Option<String>,
    /// Reason to deliver the record with, until the turn's input is saved.
    settles: Option<&'static str>,
    /// This turn runs the recorded continuation.
    continues: bool,
    /// The client stopped this turn to send it again.
    retried: bool,
}

static TURNS: LazyLock<Mutex<HashMap<String, RecoveryTurn>>> = LazyLock::new(Default::default);

/// Every change of a record runs under this one lock: an exit or a reload may
/// write a new intent while the turn it cuts still settles the old one.
/// shortcut: one lock for all sessions, split it if recovery writes ever queue
fn locked<R>(change: impl FnOnce(&mut HashMap<String, RecoveryTurn>) -> R) -> R {
    crate::util::run_blocking_io(|| {
        change(&mut TURNS.lock().unwrap_or_else(PoisonError::into_inner))
    })
}

fn warn_failed(session_id: &str, step: &str, result: Result<()>) {
    if let Err(error) = result {
        crate::logging::warn(&format!(
            "reload recovery store: {step} failed session={session_id}: {error:#}"
        ));
    }
}

/// Write a new intent. The turn it cuts no longer settles the older record.
pub(super) fn replace_record(mut record: ReloadRecoveryRecord) -> Result<()> {
    locked(|turns| {
        let turn = turns.get_mut(&record.session_id);
        record.directive.automatic = turn.as_ref().is_some_and(|turn| turn.automatic);
        let text = &mut record.directive.continuation_message;
        if *text == interrupted_text() {
            let cut = turn.as_ref().and_then(|turn| turn.cut.clone());
            *text = cut::tag(text, cut.as_deref());
        }
        write_record(&record)?;
        if let Some(turn) = turn {
            (turn.settles, turn.continues) = (None, false);
        }
        Ok(())
    })
}

/// A turn was accepted. The record keeps its state until the turn's input is
/// on disk, so a daemon stop before that still leaves the continuation owed.
pub(in crate::server) fn accepted(
    session_id: &str,
    identity: &TurnIdentity,
    automatic: bool,
    reminder: Option<&str>,
    accepted_by: &'static str,
) {
    let mut turn = RecoveryTurn {
        identity: identity.clone(),
        automatic,
        cut: None,
        settles: None,
        continues: false,
        retried: false,
    };
    let result = locked(|turns| {
        let read = peek_for_session(session_id);
        if let Ok(Some(record)) = &read {
            let text = &record.directive.continuation_message;
            if !record.finished && reminder.is_some_and(|reminder| record.is_continued_by(reminder))
            {
                turn.settles = Some(accepted_by);
                turn.continues = true;
                turn.automatic = record.directive.automatic;
                turn.cut = cut::id(text).map(str::to_owned);
            } else if record.is_closed()
                || !automatic && !record.finished && !record.is_pending_reload()
            {
                turn.settles = Some(SUPERSEDED);
            }
        }
        turns.insert(session_id.to_owned(), turn);
        // A later prompt is no part of the cut turn: stop offering its answer.
        let mut record = match read? {
            Some(record) if !automatic && record.finished && record.directive.accepted => record,
            _ => return Ok(()),
        };
        if record.is_closed() {
            // Until the prompt is saved, the transcript ends in the cut turn.
            return Ok(());
        }
        record.directive.accepted = false;
        write_record(&record)
    });
    warn_failed(session_id, "accept", result);
}

/// The turn's input is on disk and the model has not been asked yet.
pub(crate) fn input_saved(session_id: &str, identity: &TurnIdentity) {
    let result = locked(|turns| match turns.get_mut(session_id) {
        Some(turn) if turn.identity == *identity => settle(session_id, turn, false),
        _ => Ok(()),
    });
    warn_failed(session_id, "delivery", result);
}

/// The turn ended. A failed continuation stays open for the client's retry.
pub(in crate::server) fn ended(session_id: &str, identity: &TurnIdentity, ok: bool) {
    let result = locked(|turns| {
        let Some(mut turn) = turns
            .get(session_id)
            .is_some_and(|turn| turn.identity == *identity)
            .then(|| turns.remove(session_id))
            .flatten()
        else {
            return Ok(());
        };
        if ok && !turn.retried {
            settle(session_id, &mut turn, true)
        } else {
            Ok(())
        }
    });
    warn_failed(session_id, "completion", result);
}

/// A client stops the running turn. The user is done with the work, unless the
/// client stops a stalled turn only to send it again.
pub(in crate::server) fn stopped(session_id: &str, retry: bool) {
    let result = locked(|turns| match turns.get_mut(session_id) {
        Some(turn) if retry => {
            turn.retried = true;
            Ok(())
        }
        Some(turn) if turn.continues => settle(session_id, turn, true),
        _ => Ok(()),
    });
    warn_failed(session_id, "stop", result);
}

/// The session was closed and no client shows it. That ends its continuation
/// like a stop, also one that is still owed and that no turn runs yet.
#[cfg(test)]
pub fn session_closed(session_id: &str) {
    warn_failed(session_id, "close", try_session_closed(session_id));
}

pub(in crate::server) fn try_session_closed(session_id: &str) -> Result<()> {
    locked(|turns| {
        if let Some(turn) = turns.get_mut(session_id) {
            (turn.settles, turn.continues) = (None, false);
        }
        match peek_for_session(session_id)? {
            Some(record) if !record.finished => deliver(session_id, Some(SESSION_CLOSED), true),
            _ => Ok(()),
        }
    })
}

fn settle(session_id: &str, turn: &mut RecoveryTurn, ended: bool) -> Result<()> {
    let reason = turn.settles.take();
    if reason.is_none() && !(ended && turn.continues) {
        return Ok(());
    }
    let finished = ended || !turn.continues;
    turn.continues &= !finished;
    deliver(session_id, reason, finished)
}

/// The record's work needs no continuation any more, whatever turn runs.
pub(in crate::server) fn retire(
    session_id: &str,
    reason: &'static str,
    applies: impl FnOnce(&ReloadRecoveryRecord) -> bool,
) -> Result<bool> {
    locked(|_| match peek_for_session(session_id)? {
        Some(record) if !record.finished && applies(&record) => {
            deliver(session_id, Some(reason), true).map(|()| true)
        }
        _ => Ok(false),
    })
}

fn deliver(session_id: &str, reason: Option<&str>, finished: bool) -> Result<()> {
    let Some(mut record) = peek_for_session(session_id)? else {
        return Ok(());
    };
    record.status = ReloadRecoveryStatus::Delivered;
    record.finished = finished;
    if let Some(reason) = reason {
        record.delivered_at = Some(chrono::Utc::now().to_rfc3339());
        record.reason = reason.to_owned();
        record.directive.accepted = !matches!(reason, SUPERSEDED | TRANSCRIPT_REPLACED);
    }
    write_record(&record)?;
    let Some(reason) = reason else {
        return Ok(());
    };
    // Leftover selfdev context must not outlive delivery, or History could
    // rebuild this continuation later.
    if let Err(error) = crate::tool::selfdev::ReloadContext::load_for_session(session_id) {
        crate::logging::warn(&format!(
            "Could not consume delivered reload context for {session_id}: {error}"
        ));
    }
    crate::server::reload_trace::record_value(
        &record.reload_id,
        "intent_delivered",
        serde_json::json!({
            "session_id": session_id,
            "role": record.role.as_str(),
            "accepted_by": reason,
        }),
    );
    crate::logging::info(&format!(
        "reload recovery store: delivered intent reload_id={} session={session_id} role={} accepted_by={reason}",
        record.reload_id,
        record.role.as_str(),
    ));
    Ok(())
}

/// A reminder whose continuation must not run (again).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server) struct Replay {
    /// Nothing continued the cut turn: another message took its place, or its
    /// session was closed.
    pub superseded: bool,
    /// Other hidden text the client joined to the continuation.
    pub rest: Option<String>,
}

pub(in crate::server) fn replay(session_id: &str, reminder: &str) -> Result<Option<Replay>> {
    let Some(record) = peek_for_session(session_id)? else {
        return Ok(None);
    };
    let text = &record.directive.continuation_message;
    let Some(found) = cut::find(reminder, text) else {
        return Ok(None);
    };
    // Asks for an older cut than the one on record.
    let stale = matches!((found.id, cut::id(text)), (Some(old), Some(new)) if old != new);
    let superseded = stale
        || record.reason == SUPERSEDED
        || record.is_closed()
        || locked(|turns| {
            turns
                .get(session_id)
                .is_some_and(|turn| turn.settles == Some(SUPERSEDED))
        });
    let refused = superseded
        || record.finished
        // The first delivery failed or still runs. Only a client that says it
        // is retrying may run it again, not a second copy of the same offer.
        || record.status == ReloadRecoveryStatus::Delivered && found.before.is_empty();
    Ok(refused.then(|| Replay {
        superseded,
        rest: found.rest(),
    }))
}

pub(super) mod cut {
    use crate::tool::selfdev::INTERRUPTED_TURN_TAG as OPEN;
    pub(in crate::server::reload_recovery) use crate::tool::selfdev::interrupted_turn_id as id;

    pub(in crate::server::reload_recovery) fn tag(text: &str, cut: Option<&str>) -> String {
        let now = chrono::Utc::now().timestamp_micros();
        let cut = cut.map_or_else(|| format!("{now:x}"), str::to_owned);
        format!("{text}{OPEN}{cut}.{now:x})")
    }

    pub(in crate::server::reload_recovery) struct Found<'a> {
        pub before: &'a str,
        pub id: Option<&'a str>,
        after: &'a str,
    }

    impl Found<'_> {
        pub(super) fn rest(&self) -> Option<String> {
            let before = self
                .before
                .trim()
                .trim_start_matches(crate::tool::selfdev::EXECUTION_RETRY_PREFIX.trim());
            let rest = [before.trim(), self.after.trim()];
            let rest: Vec<_> = rest.into_iter().filter(|text| !text.is_empty()).collect();
            (!rest.is_empty()).then(|| rest.join("\n\n"))
        }
    }

    /// The continuation as whole lines of a reminder, of whichever cut. Clients
    /// join other hidden text in front of it and behind it.
    pub(in crate::server::reload_recovery) fn find<'a>(
        reminder: &'a str,
        text: &str,
    ) -> Option<Found<'a>> {
        let base = match text.rsplit_once(OPEN) {
            Some((base, _)) if id(text).is_some() => base,
            _ => text,
        };
        if base.is_empty() {
            return None;
        }
        reminder.match_indices(base).find_map(|(at, _)| {
            let (before, rest) = (&reminder[..at], &reminder[at + base.len()..]);
            let line = rest.lines().next().unwrap_or("");
            let id = id(line).filter(|_| line.starts_with(OPEN));
            let whole = before.is_empty() || before.ends_with('\n');
            (whole && (id.is_some() || line.is_empty())).then(|| Found {
                before,
                id,
                after: &rest[line.len()..],
            })
        })
    }
}

#[cfg(test)]
#[path = "reload_recovery_turns_tests.rs"]
mod tests;
