// Purpose: Expose live daemon sessions and deliver phone prompts and images through their current agents.
// Invariants: Retry transient idle locks briefly and queue only for a session still known to be busy.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/mobile_context.rs
// ├── crates/jcode-app-core/src/server/mobile_session_actions.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// └── crates/jcode-app-core/src/server/mobile_local_tests.rs
//! Lets the iOS app message sessions that are running in this daemon.
//!
//! `jcode_base::mobile_runner` owns the account API side (presence report,
//! claim, completion). This module is the daemon side: which sessions are
//! live, and how a phone message enters one. A message is handled like a
//! prompt typed in the session's own window: it starts a turn when the
//! session is idle and is queued behind the current turn when it is busy.

use super::live_turn::{
    LiveTurnInput, LiveTurnSwarmContext, idle_live_agent, start_prompt, take_back_unread_prompt,
};
use super::state::{put_back, queue_soft_interrupt_with_images_for_session};
use super::{SessionAgents, SessionInterruptQueues};
use crate::mobile_runner::{
    LiveAccountUsage, LiveSession, LiveSessionContext, LocalSessionActions, LocalSessionHost,
};
use anyhow::Result;
use jcode_agent_runtime::SoftInterruptSource;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

#[path = "mobile_session_actions.rs"]
mod actions;
#[path = "mobile_context.rs"]
mod context;

/// How long an idle-looking session may hold its agent lock (history load,
/// attach, save) before the message is queued instead of started.
const IDLE_START_WAIT: Duration = Duration::from_secs(4);
const IDLE_START_RETRY: Duration = Duration::from_millis(100);

#[derive(Clone)]
pub(super) struct DaemonSessions {
    pub provider: Arc<dyn crate::provider::Provider>,
    pub mcp_pool: Arc<tokio::sync::OnceCell<Arc<crate::mcp::SharedMcpPool>>>,
    pub sessions: SessionAgents,
    pub soft_interrupt_queues: SessionInterruptQueues,
    pub swarm: LiveTurnSwarmContext,
}

impl DaemonSessions {
    /// `Some(busy)` when the session can be driven from this daemon.
    async fn member_state(&self, session_id: &str) -> Option<bool> {
        let members = self.swarm.members.read().await;
        let member = members.get(session_id)?;
        let drivable =
            member.is_headless || !member.event_txs.is_empty() || !member.event_tx.is_closed();
        drivable.then(|| member.status == "running")
    }

    async fn live(&self) -> Vec<LiveSession> {
        let agents: Vec<_> = self
            .sessions
            .read()
            .await
            .iter()
            .map(|(id, agent)| (id.clone(), Arc::clone(agent)))
            .collect();
        let mut live = Vec::with_capacity(agents.len());
        for (session_id, agent) in agents {
            // An idle migrated copy cannot accept turns on this computer.
            // A locked agent may be mid-turn, so never wait on that lock
            // just to publish presence.
            if agent
                .try_lock()
                .is_ok_and(|agent| agent.session_lease_blocked())
            {
                continue;
            }
            if let Some(busy) = self.member_state(&session_id).await {
                live.push(LiveSession { session_id, busy });
            }
        }
        live
    }

    async fn deliver_message(
        &self,
        session_id: &str,
        text: &str,
        images: Vec<(String, String)>,
        inline_html: bool,
    ) -> Result<()> {
        let Some(delivery) = self
            .start_or_queue(session_id, text, images, inline_html)
            .await?
        else {
            return Ok(());
        };
        let Some(agent) = self.sessions.read().await.get(session_id).cloned() else {
            return Ok(());
        };
        let (host, session_id) = (self.clone(), session_id.to_string());
        tokio::spawn(async move {
            let Some((guard, message)) =
                take_back_unread_prompt(&session_id, &host.sessions, &agent, &delivery).await
            else {
                return;
            };
            let queue = guard.soft_interrupt_queue();
            let input = LiveTurnInput::queued(&message, inline_html);
            if !start_prompt(&session_id, guard, input, &host.swarm).await {
                crate::logging::warn(&format!("Phone message for {session_id} stays queued"));
                put_back(&queue, message);
            }
        });
        Ok(())
    }

    /// Start a turn for the message, or queue it behind the running one.
    /// Its delivery id when it was queued.
    async fn start_or_queue(
        &self,
        session_id: &str,
        text: &str,
        images: Vec<(String, String)>,
        inline_html: bool,
    ) -> Result<Option<String>> {
        if !self.sessions.read().await.contains_key(session_id) {
            anyhow::bail!("that session is no longer running on this computer");
        }
        let deadline = tokio::time::Instant::now() + IDLE_START_WAIT;
        loop {
            if let Some(agent) =
                idle_live_agent(session_id, &self.sessions, &self.swarm.members).await
            {
                let input = LiveTurnInput::prompt(text, images.clone(), inline_html);
                if start_prompt(session_id, agent, input, &self.swarm).await {
                    return Ok(None);
                }
            }
            let Some(busy) = self.member_state(session_id).await else {
                anyhow::bail!("that session is no longer open on this computer");
            };
            // A running turn drains its queue. An idle session never would,
            // so wait out the brief lock instead of stranding the message.
            if busy || tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(IDLE_START_RETRY).await;
        }
        if self.member_state(session_id).await != Some(true) {
            anyhow::bail!("that session cannot take a message right now; try again in a moment");
        }
        // A soft interrupt joins an already issued turn. Never change the
        // active issuer or leak this phone's opt-in to a later turn.
        let delivery = crate::soft_interrupt_store::new_delivery_id();
        if queue_soft_interrupt_with_images_for_session(
            session_id,
            text.to_string(),
            images,
            false,
            SoftInterruptSource::User,
            Some(delivery.clone()),
            &self.soft_interrupt_queues,
            &self.sessions,
        )
        .await
        {
            Ok(Some(delivery))
        } else {
            anyhow::bail!("that session is busy and could not queue the message")
        }
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl LocalSessionHost for DaemonSessions {
    fn session_actions(&self) -> Option<&dyn LocalSessionActions> {
        Some(self)
    }

    fn live_sessions(&self) -> BoxFuture<'_, Vec<LiveSession>> {
        Box::pin(self.live())
    }

    fn live_contexts<'a>(
        &'a self,
        sessions: &'a [LiveSession],
        machine: &'a str,
    ) -> BoxFuture<'a, HashMap<String, LiveSessionContext>> {
        Box::pin(context::collect(self, sessions, machine))
    }

    fn cached_account_usage(&self) -> LiveAccountUsage {
        super::account_usage::cached_mobile_usage()
    }

    fn deliver<'a>(&'a self, session_id: &'a str, text: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.deliver_message(session_id, text, Vec::new(), false))
    }

    fn deliver_prompt<'a>(
        &'a self,
        session_id: &'a str,
        text: &'a str,
        images: Vec<(String, String)>,
        inline_html: bool,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.deliver_message(session_id, text, images, inline_html))
    }

    fn deliver_images<'a>(
        &'a self,
        session_id: &'a str,
        text: &'a str,
        images: Vec<(String, String)>,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.deliver_message(session_id, text, images, false))
    }
}

pub(super) fn spawn(host: DaemonSessions) {
    crate::mobile_runner::spawn_local_runner(Arc::new(host));
}
