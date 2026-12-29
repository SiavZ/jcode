//! Purpose: Deliver durable scheduled claims through live sessions or headless agents.
//! Invariants: Hold ownership across delivery, persist admission before effects, poll cancellation, fence settlement.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/runner_delivery.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/ambient/workflow_mirror.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-base/src/session/clone_policy.rs
//! ├── crates/jcode-protocol/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/ambient/runner_delivery.rs
//! └── crates/jcode-app-core/src/ambient/runner.rs
use super::*;

impl AmbientRunnerHandle {
    pub(super) async fn wait_for_request_done(
        client: &mut crate::server::Client,
        request_id: u64,
    ) -> anyhow::Result<()> {
        loop {
            match client.read_event().await? {
                crate::protocol::ServerEvent::Done { id } if id == request_id => return Ok(()),
                crate::protocol::ServerEvent::Error { id, message, .. } if id == request_id => {
                    anyhow::bail!(message)
                }
                _ => continue,
            }
        }
    }

    pub(super) async fn notify_live_session(
        &self,
        session_id: &str,
        message: &str,
    ) -> anyhow::Result<()> {
        self.notify_live_session_with_timeout(
            session_id,
            message,
            std::time::Duration::from_secs(30),
        )
        .await
    }

    pub(super) async fn notify_live_session_with_timeout(
        &self,
        session_id: &str,
        message: &str,
        timeout: std::time::Duration,
    ) -> anyhow::Result<()> {
        tokio::time::timeout(timeout, async {
            let mut client = crate::server::Client::connect().await?;
            let request_id = client.notify_session(session_id, message).await?;
            Self::wait_for_request_done(&mut client, request_id).await
        })
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "Scheduled notification acknowledgement deadline elapsed; outcome uncertain"
            )
        })?
    }

    async fn run_scheduled_reminder(agent: &mut Agent, reminder: &str) -> anyhow::Result<()> {
        let turn = agent
            .run_once_capture_with_display_role(
                reminder,
                Some(crate::session::StoredDisplayRole::System),
            )
            .await?;
        anyhow::ensure!(
            !turn.interrupted,
            "Scheduled turn interrupted after admission"
        );
        Ok(())
    }

    async fn resume_dead_session_with_reminder(
        &self,
        provider: &Arc<dyn Provider>,
        item: &ScheduledItem,
        session_id: &str,
    ) -> anyhow::Result<()> {
        let reminder = ambient::format_scheduled_session_message(item);
        // Run on the server's own agent so a client resuming the session
        // during this turn attaches to it instead of restoring a second writer.
        // It stays loaded, so closing it here could close an attached client.
        if let Some(agent) = crate::server::owned_session_agent(session_id, provider).await {
            let agent = agent?;
            let mut agent = agent.lock().await;
            anyhow::ensure!(
                !agent.session_lease_blocked(),
                "session {session_id} is leased elsewhere"
            );
            return Self::run_scheduled_reminder(&mut agent, &reminder).await;
        }
        let session = Session::load(session_id)?;
        let cycle_provider = provider.fork();
        let registry = tool::Registry::new(cycle_provider.clone()).await;
        if session.is_canary {
            registry.register_selfdev_tools().await;
        }
        let mut agent = Agent::new(cycle_provider, registry);
        agent.set_debug(session.is_debug);
        agent.restore_session(session_id)?;
        let result = Self::run_scheduled_reminder(&mut agent, &reminder).await;
        agent.mark_closed();
        result
    }

    pub(super) async fn spawn_session_for_scheduled_item(
        &self,
        provider: &Arc<dyn Provider>,
        item: &ScheduledItem,
        parent_session_id: &str,
    ) -> anyhow::Result<String> {
        let mut child = match Session::load(parent_session_id) {
            Ok(parent) => {
                let mut child = parent.clone_for_fork();
                child.title = item
                    .task_description
                    .clone()
                    .or_else(|| Some("Scheduled task".into()));
                child.model = parent
                    .effective_agent_model("ambient", crate::config::Config::load().ambient.model)
                    .filter(|model| model != "inherit")
                    .or_else(|| parent.model.clone());
                child.working_dir = item
                    .working_dir
                    .clone()
                    .or_else(|| parent.working_dir.clone());
                child
            }
            Err(err) => {
                logging::warn(&format!(
                    "Ambient runner: failed to load parent session {} for spawned scheduled task {}; creating a fresh child instead: {}",
                    parent_session_id, item.id, err
                ));
                let mut child = Session::create(
                    Some(parent_session_id.to_string()),
                    Some(
                        item.task_description
                            .clone()
                            .unwrap_or_else(|| "Scheduled task".to_string()),
                    ),
                );
                child.working_dir = item.working_dir.clone();
                child
            }
        };
        child.status = crate::session::SessionStatus::Closed;
        child.save()?;
        let child_session_id = child.id.clone();
        let child_is_canary = child.is_canary;
        let child_is_debug = child.is_debug;
        let cycle_provider = provider.fork();
        let registry = tool::Registry::new(cycle_provider.clone()).await;
        if child_is_canary {
            registry.register_selfdev_tools().await;
        }
        let mut agent = Agent::try_new_with_session(cycle_provider, registry, child, None)?;
        agent.set_debug(child_is_debug);
        if item.working_dir.is_some() {
            agent.set_working_dir_for_pending_context(item.working_dir.clone());
        }
        let reminder = ambient::format_scheduled_session_message(item);
        let result = Self::run_scheduled_reminder(&mut agent, &reminder).await;
        agent.mark_closed();
        result.map(|()| child_session_id)
    }

    pub(super) async fn deliver_scheduled_direct_item(
        &self,
        provider: &Arc<dyn Provider>,
        item: &ScheduledItem,
    ) -> anyhow::Result<()> {
        match &item.target {
            ScheduleTarget::Ambient => Ok(()),
            ScheduleTarget::Session { session_id } => {
                let reminder = ambient::format_scheduled_session_message(item);
                match self.notify_live_session(session_id, &reminder).await {
                    Ok(()) => {
                        logging::info(&format!(
                            "Ambient runner: delivered scheduled task {} to live session {}",
                            item.id, session_id
                        ));
                        Ok(())
                    }
                    Err(err) => {
                        if !err.to_string().contains("not currently live") {
                            return Err(err);
                        }
                        logging::info(&format!(
                            "Ambient runner: live delivery for {} fell back to headless resume: {}",
                            session_id, err
                        ));
                        self.resume_dead_session_with_reminder(provider, item, session_id)
                            .await
                    }
                }
            }
            ScheduleTarget::Spawn { parent_session_id } => {
                let spawned = self
                    .spawn_session_for_scheduled_item(provider, item, parent_session_id)
                    .await?;
                logging::info(&format!(
                    "Ambient runner: spawned scheduled task {} into child session {} from {}",
                    item.id, spawned, parent_session_id
                ));
                Ok(())
            }
        }
    }

    pub(super) async fn deliver_direct_claim(
        &self,
        queue: &mut ambient::ScheduledQueue,
        claim: &ambient::DeliveryClaim,
        delivery: impl Future<Output = anyhow::Result<()>>,
    ) -> anyhow::Result<()> {
        if !queue.begin_delivery(claim)? {
            return Ok(());
        }
        let id = &claim.item.id;
        let mut held = self.with_workflows(|w| w.begin(id, Utc::now()));
        tokio::pin!(delivery);
        let mut check = tokio::time::interval(Duration::from_millis(100));
        let outcome = loop {
            tokio::select! {
                biased;
                _ = check.tick() => {
                    if !queue.claim_current(claim)? { break None; }
                    // The queue stays authoritative; a workflow fence-out only stops the mirror.
                    if let Some(h) = held.as_mut()
                        && self.with_workflows(|w| w.heartbeat(h, Utc::now())) != Some(true)
                    {
                        held = None;
                    }
                }
                result = &mut delivery => {
                    // Cancellation can win after the last poll, even on a successful response.
                    let delivered = result.is_ok();
                    let error = result.err().map(|e| format!("{e:#}"));
                    let accepted = queue.finish_delivery(claim, error)?;
                    break accepted.then_some(delivered);
                }
            }
        };
        if let Some(h) = held {
            self.with_workflows(|w| match outcome {
                Some(delivered) => w.finish(h, id, delivered, Utc::now()),
                None => w.cancel(id, Utc::now()),
            });
        }
        Ok(())
    }

    pub(super) async fn deliver_ready_direct_items(
        &self,
        provider: &Arc<dyn Provider>,
    ) -> anyhow::Result<()> {
        let mut manager = AmbientManager::new()?;
        while let Some(claim) = manager.queue_mut().claim_direct()? {
            if let ScheduleTarget::Session { session_id } = &claim.item.target
                && let Err(error) = Session::load(session_id)
            {
                manager.queue_mut().finish_delivery(
                    &claim,
                    Some(format!("Target unavailable before delivery: {error:#}")),
                )?;
                continue;
            }
            let delivery = self.deliver_scheduled_direct_item(provider, &claim.item);
            self.deliver_direct_claim(manager.queue_mut(), &claim, delivery)
                .await?;
        }
        self.with_workflows(|w| {
            w.dispatch_outbox(|intent| {
                logging::info(&format!(
                    "Ambient workflow: {} for scheduled task {}",
                    intent.operation, intent.idempotency_key
                ));
                Ok(format!("logged:{}", intent.idempotency_key))
            })
        });
        Ok(())
    }

    /// Runs one call against the daemon's workflow store, opening it on first
    /// use. Errors are logged and never block scheduled delivery.
    fn with_workflows<T>(
        &self,
        call: impl FnOnce(&mut ambient::workflow_mirror::WorkflowMirror) -> anyhow::Result<T>,
    ) -> Option<T> {
        let mut slot = self
            .inner
            .workflows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            match ambient::workflow_mirror::WorkflowMirror::open_default() {
                Ok(mirror) => *slot = Some(mirror),
                Err(error) => {
                    logging::warn(&format!("Ambient workflow store unavailable: {error:#}"));
                    return None;
                }
            }
        }
        let mirror = slot.as_mut()?;
        match call(mirror) {
            Ok(value) => Some(value),
            Err(error) => {
                logging::warn(&format!("Ambient workflow record: {error:#}"));
                None
            }
        }
    }
}
