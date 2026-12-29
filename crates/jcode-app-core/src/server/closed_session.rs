// Purpose: Commit session retirement under the execution owner before reporting success.
// Invariants: A concurrent viewer, a stale turn or another socket cannot retire this writer.
use super::reload_recovery::recovery_turns;
use super::state::SessionInterruptQueues;
use crate::protocol::ServerEvent;
use crate::session::{Session, SessionStatus};
use anyhow::Result;

pub(super) fn response(id: u64, result: Result<()>) -> ServerEvent {
    match result {
        Ok(()) => ServerEvent::SessionRetired { id },
        Err(error) => ServerEvent::Error {
            id,
            message: format!("Could not stop the session. Retry Stop or close. {error:#}"),
            retry_after_secs: None,
            server_resumes: false,
        },
    }
}

async fn cleanup(id: &str) -> Result<()> {
    super::stop_pending_resume(id)?;
    recovery_turns::try_session_closed(id)?;
    crate::soft_interrupt_store::clear(id)?;
    anyhow::ensure!(
        crate::background::global()
            .end_reload_wakes(id, |_| true)
            .await,
        "Pending wake cleanup failed"
    );
    Ok(())
}

async fn commit(session: &mut Session, worker: bool) -> Result<()> {
    if !session.needs_execution_lock() {
        return cleanup(&session.id).await;
    }
    if worker {
        session.set_status(SessionStatus::Closed);
    }
    if Session::pending_retirement(&session.id)?.is_none() {
        super::run_blocking_io(|| session.begin_retirement())?;
    }
    cleanup(&session.id).await?;
    super::run_blocking_io(|| session.finish_retirement())
}

/// The offline and vacant paths share the same lock as cold attach. Do not
/// touch waits or queues before excluding a live writer on another socket.
pub async fn end_closed_session(id: &str) -> Result<()> {
    vacant(id, false).await
}

async fn vacant(id: &str, worker: bool) -> Result<()> {
    let _owner = Session::lock_execution(id)?;
    let mut session = if let Some(session) = Session::pending_retirement(id)? {
        session
    } else {
        match super::run_blocking_io(|| Session::load_for_execution(id)) {
            Ok(session) => session,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    && !crate::session::session_path(id)?.try_exists()?
                    && !crate::session::session_journal_path(id)?.try_exists()? =>
            {
                let path = Session::claude_unread_path(id)?;
                if path.try_exists()? {
                    std::fs::remove_file(&path)?;
                    #[cfg(unix)]
                    if let Some(dir) = path.parent() {
                        std::fs::File::open(dir)?.sync_all()?;
                    }
                }
                return cleanup(id).await;
            }
            Err(error) => return Err(error),
        }
    };
    commit(&mut session, worker).await
}

async fn retire_live(
    id: &str,
    agent: &tokio::sync::Mutex<crate::agent::Agent>,
    observer: &crate::agent::TurnObserver,
    queues: &SessionInterruptQueues,
    close: bool,
    shared_owner: Option<&str>,
    worker: bool,
) -> Result<()> {
    let done = async {
        // The client loop still owns the publication pin of the just-ended
        // task. Wait on the actual writer, not its queued completion event.
        let mut agent = agent.lock().await;
        anyhow::ensure!(
            agent.session_id() == id
                && agent.server_turn_observer().runtime_generation()
                    == observer.runtime_generation(),
            "Session changed during close"
        );
        if !close && !agent.on_claude_code() && !Session::claude_unread_path(id)?.try_exists()? {
            return Ok(());
        }
        let session = agent.retirement_session()?;
        if close {
            commit(session, worker).await?;
            if let Some(queue) = queues.read().await.get(id).cloned() {
                queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clear();
            }
        } else if let Some(owner) = shared_owner {
            Session::retire_claude_owner(id, owner)?;
        } else if session.needs_execution_lock() {
            session.commit_input_boundary()?;
        }
        Ok(())
    };
    tokio::time::timeout(std::time::Duration::from_secs(8), done).await?
}

pub(super) async fn after_cancel(
    id: &str,
    agent: &tokio::sync::Mutex<crate::agent::Agent>,
    observer: &crate::agent::TurnObserver,
    queues: &SessionInterruptQueues,
    close: bool,
    shared_owner: Option<&str>,
) -> Result<()> {
    retire_live(id, agent, observer, queues, close, shared_owner, false).await
}

/// Caller holds the session reservation and has checked viewer/worker ownership.
pub(super) async fn reserved(
    id: &str,
    sessions: &super::SessionAgents,
    queues: &SessionInterruptQueues,
    worker: bool,
) -> Result<()> {
    let agent = sessions.read().await.get(id).cloned();
    let Some(agent) = agent else {
        return vacant(id, worker).await;
    };
    let observer = sessions
        .turn_observer(id)
        .ok_or_else(|| anyhow::anyhow!("Runtime retiring"))?;
    let _guard = observer.retire(None)?;
    super::swarm::cancel_session_turn(id).await?;
    retire_live(id, &agent, &observer, queues, true, None, worker).await
}

#[cfg(test)]
#[tokio::test]
async fn offline_close_retires_unread_input_before_returning() {
    use crate::session::Session;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut session = Session::create(None, None);
    let msg = crate::message::Message::user("unread");
    let id = session.add_message(msg.role, msg.content);
    session.save_prepared().unwrap();
    let path = Session::claude_unread_path(&session.id).unwrap();
    crate::storage::write_bytes(&path, b"corrupt").unwrap();
    let owner = Session::lock_execution(&session.id).unwrap();
    assert!(end_closed_session(&session.id).await.is_err());
    assert!(path.exists());
    drop(owner);
    end_closed_session(&session.id).await.unwrap();
    assert!(!path.exists());
    assert_eq!(
        Session::load(&session.id).unwrap().retained_through,
        Some(id)
    );
}
