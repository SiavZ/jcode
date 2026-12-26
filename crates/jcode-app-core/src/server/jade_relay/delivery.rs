// Purpose: Deliver phone prompts to live agents and finish the reserved turn event stream.
// Invariants: Queue a busy existing session but wait for a newly launched session. Read only replies after this prompt.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// └── crates/jcode-app-core/src/server/jade_relay/listener.rs
use super::super::client_lifecycle::process_reserved_message_streaming_mpsc;
use super::super::live_turn::{keep_unsaved, lock_between_turns, take_back_unread_prompt};
use super::super::state::{
    TurnEventChannel, put_back, queue_soft_interrupt_with_images_for_session,
};
use super::*;
use jcode_agent_runtime::SoftInterruptMessage;

pub(in crate::server) async fn deliver_to_session(
    session_id: &str,
    text: &str,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<String> {
    let agent = {
        let guard = sessions.read().await;
        guard.get(session_id).cloned()
    };
    let Some(agent) = agent else {
        anyhow::bail!("session '{session_id}' is not live in this Jcode server")
    };

    // Only a running turn reads the queue. A lock held for anything else, such
    // as an attach, is waited out below.
    let turn_active = sessions
        .turn_observer(session_id)
        .is_some_and(|observer| observer.snapshot().1.is_some());
    if turn_active {
        let content = format!("[jade relay message from user]\n{text}");
        let delivery = crate::soft_interrupt_store::new_delivery_id();
        let queued = queue_soft_interrupt_with_images_for_session(
            session_id,
            content,
            Vec::new(),
            false,
            SoftInterruptSource::User,
            Some(delivery.clone()),
            soft_interrupt_queues,
            sessions,
        )
        .await;
        if queued {
            let (session_id, sessions) = (session_id.to_string(), sessions.clone());
            tokio::spawn(run_unread_prompt(
                session_id,
                sessions,
                Arc::downgrade(&agent),
                delivery,
                swarm_members,
            ));
            return Ok("Message queued for the running session.".to_string());
        }
        anyhow::bail!("session '{session_id}' is busy and could not accept a queued interrupt")
    }

    run_relay_turn(agent, session_id, text, swarm_members).await
}

/// Give the queued prompt a turn of its own if no running turn read it, and
/// again after a turn that could not save it.
async fn run_unread_prompt(
    session_id: String,
    sessions: SessionAgents,
    agent: std::sync::Weak<tokio::sync::Mutex<crate::agent::Agent>>,
    delivery: String,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    loop {
        // Owns nothing while it waits for the disk, so the session can unload.
        let Some(agent) = agent.upgrade() else {
            return;
        };
        let taken = take_back_unread_prompt(&session_id, &sessions, &agent, &delivery).await;
        drop(agent);
        let Some((mut guard, message)) = taken else {
            return;
        };
        let queue = guard.soft_interrupt_queue();
        if let Some(delay) = guard.disk_retry_delay() {
            put_back(&queue, message);
            drop(guard);
            tokio::time::sleep(delay).await;
            continue;
        }
        let lease = match guard.claim_server_turn() {
            Ok(lease) => lease,
            Err(error) => {
                crate::logging::warn(&format!(
                    "Relay message for {session_id} stays queued: {error:#}"
                ));
                put_back(&queue, message);
                return;
            }
        };
        guard.turn_delivery.clone_from(&message.client_id);
        let text = message.content.clone();
        let members = Arc::clone(&swarm_members);
        // Attached clients saw the turn's error.
        let Err(error) =
            run_reserved_relay_turn(guard, lease, &session_id, &text, Some(message), members).await
        else {
            return;
        };
        crate::logging::warn(&format!("Relay turn failed for {session_id}: {error:#}"));
    }
}

pub(in crate::server) async fn deliver_to_launched_session(
    session_id: &str,
    text: &str,
    sessions: &SessionAgents,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<String> {
    let agent = {
        let guard = sessions.read().await;
        guard.get(session_id).cloned()
    };
    let Some(agent) = agent else {
        anyhow::bail!("session '{session_id}' is not live in this Jcode server")
    };

    // A just-spawned headed TUI briefly owns the agent lock while it subscribes
    // and restores history. For launch commands, wait for that startup work and
    // run the first prompt as a normal turn instead of falling back to a soft
    // interrupt queue that may not be processed until a later turn.
    run_relay_turn(agent, session_id, text, swarm_members).await
}

async fn run_relay_turn(
    agent: Arc<tokio::sync::Mutex<crate::agent::Agent>>,
    session_id: &str,
    text: &str,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<String> {
    let agent = lock_between_turns(&agent).await;
    let lease = agent.claim_server_turn()?;
    run_reserved_relay_turn(agent, lease, session_id, text, None, swarm_members).await
}

async fn run_reserved_relay_turn(
    mut agent: tokio::sync::OwnedMutexGuard<crate::agent::Agent>,
    lease: crate::agent::TurnLease,
    session_id: &str,
    text: &str,
    queued: Option<SoftInterruptMessage>,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Result<String> {
    // One that waited in the queue may be from before the host left.
    if agent.turn_delivery.is_none() {
        crate::tool::client_approval::turn_starts(session_id);
    }
    let start_message_index = agent.message_count();
    let (fallback, _) = tokio::sync::mpsc::unbounded_channel();
    let events = TurnEventChannel::new(session_id.into(), swarm_members, fallback, &lease);
    // A phone message is no client request, so run it as the session's lane.
    let result = crate::session_env::with_session_client_terminal_env(
        session_id,
        process_reserved_message_streaming_mpsc(
            &mut agent,
            &lease,
            text,
            Vec::new(),
            None,
            events.sender(),
        ),
    )
    .await;
    if let (Some(queued), Err(error)) = (queued, &result) {
        keep_unsaved(&mut agent, queued, error);
    }
    agent.turn_delivery = None;
    let reply = agent.latest_assistant_text_after(start_message_index);
    let terminal = match &result {
        Ok(()) => crate::protocol::ServerEvent::Done { id: 0 },
        Err(error) => crate::protocol::ServerEvent::Error {
            server_resumes: false,
            id: 0,
            message: crate::util::format_error_chain(error),
            retry_after_secs: None,
        },
    };
    let _ = events.sender().send(terminal);
    drop(agent);
    events.finish().await;
    result?;
    Ok(reply.unwrap_or_else(|| "Message processed; no assistant text was produced.".to_string()))
}
