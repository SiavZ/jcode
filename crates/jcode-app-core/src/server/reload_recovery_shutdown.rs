// Purpose: Record attached turns cut by a daemon exit and settle their intents when a client message is accepted.
// Invariants: Only a registered, uncancelled turn of an attached client whose prompt is saved gets an intent, and an intent never outlives the turn it stands for.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_tests.rs
// └── crates/jcode-app-core/src/server/reload_shutdown_intent_tests.rs
use super::*;

/// Marks an intent written because the daemon exited, not because it reloaded.
pub(in crate::server) const SHUTDOWN_REASON: &str = "attached turn running at daemon shutdown";

/// A turn the exit really cuts: registered, not being stopped, running for an
/// attached client and not parked in a provider wait. Swarm status alone can
/// be stale, and a headless worker would be started by the next daemon.
fn exit_cuts_attached_turn(member: &crate::server::SwarmMember) -> bool {
    let id = member.session_id.as_str();
    !member.is_headless
        && member.status == "running"
        && crate::turn_cancel_registry::has_active_turn(id)
        && !crate::turn_cancel_registry::active_turn_signals(id)
            .iter()
            .any(|signal| signal.is_set())
        && crate::server::live_turn::member_accepts_automatic_turn(member)
        // Set after the turn saved its prompt. An unsaved prompt must not
        // make the next daemon continue the finished work before it.
        && crate::session::streaming_session_ids().contains(&member.session_id)
}

/// Record the attached turns this exit cuts, so the next daemon lets each
/// client continue once. Blocking I/O. Call it last before the exit: a turn
/// that ends afterwards would leave a continuation nobody owes.
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix SIGTERM handler calls it
pub(in crate::server) fn persist_shutdown_intents<'a>(
    members: impl IntoIterator<Item = &'a crate::server::SwarmMember>,
) -> usize {
    record_cut_turns(members, exit_cuts_attached_turn)
}

pub(in crate::server) fn record_cut_turns<'a>(
    members: impl IntoIterator<Item = &'a crate::server::SwarmMember>,
    cut: impl Fn(&crate::server::SwarmMember) -> bool,
) -> usize {
    let reload_id = format!("shutdown-{}", std::process::id());
    let directive = ReloadRecoveryDirective {
        reconnect_notice: None,
        continuation_message:
            crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message(),
    };
    let written: Vec<_> = members
        .into_iter()
        .filter(|member| cut(member))
        .filter(|member| {
            persist_intent(
                &reload_id,
                &member.session_id,
                ReloadRecoveryRole::InterruptedPeer,
                directive.clone(),
                SHUTDOWN_REASON,
            )
            .inspect_err(|error| {
                crate::logging::warn(&format!(
                    "Shutdown: no recovery intent for {}: {error:#}",
                    member.session_id
                ))
            })
            .is_ok()
        })
        .collect();
    // The writes take time. A turn that ended or was stopped meanwhile owes nothing.
    written
        .into_iter()
        .filter(|member| {
            cut(member)
                || path_for_session(&member.session_id)
                    .and_then(|path| remove_record_files(&path))
                    .inspect_err(|error| {
                        crate::logging::warn(&format!(
                            "Shutdown: stale recovery intent left for {}: {error:#}",
                            member.session_id
                        ))
                    })
                    .is_err()
        })
        .count()
}

/// Accepting a client message settles the session's intent. The matching
/// continuation delivers it. Any other message shows the client moved on, and
/// a shutdown intent must not continue the older turn after that.
pub(in crate::server) fn settle_on_accepted_message(
    session_id: &str,
    reminder: Option<&str>,
    accepted_by: &str,
) -> Result<()> {
    if let Some(reminder) = reminder
        && mark_delivered_if_matching_continuation(session_id, reminder, accepted_by)?
    {
        return Ok(());
    }
    retire_shutdown_intent(session_id, "superseded_by_message")
}

/// The conversation moved past the cut turn. Keep the record as delivered, not
/// deleted: a client may still send the continuation from an older History,
/// and without the record History could infer the same continuation again.
fn retire_shutdown_intent(session_id: &str, retired_by: &str) -> Result<()> {
    if let Some(record) =
        peek_for_session(session_id)?.filter(|record| record.reason == SHUTDOWN_REASON)
    {
        mark_delivered_if_matching_continuation(
            session_id,
            &record.directive.continuation_message,
            retired_by,
        )?;
    }
    Ok(())
}

/// A terminal repeats a failed continuation behind its own retry text. That may
/// run again after a turn that ran, not after a message that took its place.
pub(in crate::server) fn is_superseded(session_id: &str, reminder: &str) -> bool {
    matches!(peek_for_session(session_id), Ok(Some(r)) if r.reason == "superseded_by_message"
        && reminder.ends_with(&r.directive.continuation_message))
}

/// The answer to a continuation that must not run any more. It really ran, or
/// another message took its place and nothing continued the cut turn.
pub(in crate::server) fn replay_end(session_id: &str, id: u64) -> crate::protocol::ServerEvent {
    if !matches!(peek_for_session(session_id), Ok(Some(r)) if r.reason == "superseded_by_message") {
        return crate::protocol::ServerEvent::Done { id };
    }
    crate::protocol::ServerEvent::Error {
        id,
        message: crate::server::SUPERSEDED_CONTINUATION.into(),
        retry_after_secs: None,
        server_resumes: false,
    }
}

/// A rewind or undo replaced the transcript the cut turn belonged to.
pub(in crate::server) fn retire_on_replaced_transcript(session_id: &str) {
    if let Err(error) = retire_shutdown_intent(session_id, "transcript_replaced") {
        crate::logging::warn(&format!(
            "Failed to retire shutdown recovery intent session={session_id}: {error}"
        ));
    }
}
