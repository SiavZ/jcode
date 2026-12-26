// Purpose: Resume at daemon start the parked provider waits that need nobody to answer their tool approvals.
// Invariants: Only one daemon takes up a wait, only one never sent, and the session is unloaded again unless a client attached meanwhile.
use super::ServerRuntime;
use crate::server::client_disconnect_cleanup::cleanup_client_connection;
use crate::server::live_turn::LiveTurnSwarmContext;
use crate::server::session_manager::another_daemon_owns_session;
use crate::server::{usage_limit_resume, worker_revive};
use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;

impl ServerRuntime {
    /// No client may ever come back for these. A wait whose approving host is
    /// away stays, and so does one of a session that may have had such a host
    /// before hosts were noted: the next attach takes it up.
    pub(in crate::server) async fn resume_unattended_waits(&self) -> Result<()> {
        let parked = usage_limit_resume::parked_sessions()?;
        // A private daemon ends with its command.
        if parked.is_empty() || crate::server::lifecycle::temporary_server_enabled() {
            return Ok(());
        }
        let lock = crate::storage::jcode_dir()?.join("provider-waits.lock");
        let lock = std::fs::File::create(lock)?;
        // Another daemon that starts now takes them up. Later ones see its mark
        // on the sessions it has.
        if lock.try_lock().is_err() {
            return Ok(());
        }
        for session_id in parked {
            if let Err(error) = self.resume_unattended_wait(&session_id).await {
                crate::logging::warn(&format!(
                    "The wait of {session_id} stays for its next attach: {error:#}"
                ));
            }
        }
        Ok(())
    }

    async fn resume_unattended_wait(&self, session_id: &str) -> Result<()> {
        let members = self.swarm_state.members.read().await;
        let worker = members.get(session_id).is_some_and(|m| m.is_headless);
        drop(members);
        // Headless recovery has the workers.
        if worker || another_daemon_owns_session(session_id) {
            return Ok(());
        }
        let created = crate::session::Session::load(session_id)?.created_at;
        if !crate::tool::client_approval::runs_alone(session_id, created) {
            return Ok(());
        }
        let slot = self.sessions.reserve_vacant(session_id).await;
        if slot.existing().await.is_some() {
            return Ok(());
        }
        slot.ensure_vacant()?;
        let context = worker_revive::WorkerReviveContext {
            provider: Arc::clone(&self.provider),
            sessions: Arc::clone(&self.sessions),
            mcp_pool: Arc::clone(&self.mcp_pool),
            shutdown_signals: Arc::clone(&self.shutdown_signals),
            soft_interrupt_queues: Arc::clone(&self.soft_interrupt_queues),
        };
        let provider = self.provider.fork();
        let agent = worker_revive::restore_agent(&context, session_id, provider, false).await?;
        // One that may not be sent again is reported to the next client.
        let resumes = usage_limit_resume::wait_to_restore_on_attach(&*agent.lock().await)
            .is_some_and(|state| !state.in_flight);
        slot.publish(Arc::clone(&agent)).await?;
        drop(slot);
        let unattended = usage_limit_resume::go_on_unattended(session_id);
        if resumes {
            let swarm = LiveTurnSwarmContext::new(
                &self.swarm_state.members,
                &self.swarm_state.swarms_by_id,
                &self.event_history,
                &self.event_counter,
                &self.swarm_event_tx,
            );
            usage_limit_resume::restore_parked_wait_on_attach(session_id, &agent, swarm).await;
        }
        drop(agent);
        let (runtime, session_id) = (self.clone(), session_id.to_string());
        tokio::spawn(async move {
            // The turn's lease lasts through the wait and its retry.
            let leased = || {
                let observer = runtime.sessions.turn_observer(&session_id);
                observer.is_some_and(|observer| observer.snapshot().1.is_some())
            };
            while leased() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            drop(unattended);
            if let Err(error) = runtime.unload(&session_id).await {
                crate::logging::warn(&format!("Could not unload {session_id}: {error:#}"));
            }
        });
        Ok(())
    }

    /// As when a last client leaves. A client that is attached keeps the session.
    async fn unload(&self, session_id: &str) -> Result<()> {
        let nobody = crate::id::new_id("unattended");
        cleanup_client_connection(
            &self.sessions,
            session_id,
            false,
            false,
            &mut None,
            tokio::spawn(async {}),
            &self.swarm_state.members,
            &self.swarm_state.swarms_by_id,
            &self.swarm_state.coordinators,
            &self.swarm_state.plans,
            &self.file_touch,
            &self.channel_subscriptions,
            &self.channel_subscriptions_by_session,
            &self.client_debug_state,
            &nobody,
            &self.client_connections,
            &nobody,
            &self.shutdown_signals,
            &self.soft_interrupt_queues,
            &self.event_history,
            &self.event_counter,
            &self.swarm_event_tx,
            &tokio::sync::mpsc::unbounded_channel().0,
            Duration::ZERO,
        )
        .await?;
        Ok(())
    }
}
