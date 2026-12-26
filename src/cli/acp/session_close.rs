//! Purpose: Tell the daemon that the user closed a session this bridge has no working connection for.
//! Invariants: A running daemon decides what a close ends. Its files are changed here only when no daemon answers.
use super::*;

pub(super) fn close_request(id: u64, session_id: &str) -> Request {
    Request::Cancel {
        id,
        turn: None,
        close: Some(session_id.to_owned()),
        retry: false,
    }
}

/// Close a session over a connection of its own. The daemon may still run it,
/// for another client or for none. `Err` when a daemon runs but did not do it.
pub(super) async fn close_unattached(session_id: &str) -> Result<()> {
    let request = close_request(1, session_id);
    let asked = jcode_ext::one_shot_request(&request, |event| match event {
        ServerEvent::Done { .. } => Some(Ok(())),
        ServerEvent::Error { message, .. } => Some(Err(anyhow::anyhow!(message))),
        _ => None,
    });
    let Err(error) = asked.await else {
        return Ok(());
    };
    if !no_daemon(&error) {
        return Err(error);
    }
    crate::logging::debug(&format!("No daemon to close {session_id}: {error:#}"));
    // Either would send the closed session's request again.
    crate::server::cancel_pending_resume(session_id);
    crate::server::end_closed_session(session_id).await;
    Ok(())
}

fn no_daemon(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| matches!(io.kind(), ConnectionRefused | NotFound))
    })
}
