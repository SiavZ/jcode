//! Purpose: Execute ambient agent cycles and visible fallback.
//! Invariants: Cycle results use existing agent and tool paths.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/runner_cycle.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/tool/ambient.rs
//! ├── crates/jcode-app-core/src/tool/ambient/session_registry.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/memory.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: chrono [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/ambient/runner_cycle.rs
//! └── crates/jcode-app-core/src/ambient/runner.rs
use super::*;

impl AmbientRunnerHandle {
    fn set_running_detail(&self, detail: &str) {
        if let Err(error) = AmbientState::update(|state| {
            if let AmbientStatus::Running { detail: current } = &mut state.status {
                *current = detail.to_string();
            }
            Ok(())
        }) {
            logging::warn(&format!("Cannot persist ambient running state: {error:#}"));
        }
    }

    async fn build_cycle_context(
        &self,
        provider: &Arc<dyn Provider>,
        queue_items: &[ScheduledItem],
    ) -> anyhow::Result<(String, String, Vec<ambient::UserDirective>)> {
        let state = AmbientState::load()?;
        let memory_manager = MemoryManager::new();
        let graph_health = ambient::gather_memory_graph_health(&memory_manager);
        let recent_sessions = ambient::gather_recent_sessions(state.last_run);
        let feedback_memories = ambient::gather_feedback_memories(&memory_manager);
        let budget = ambient::ResourceBudget {
            provider: provider.name().to_string(),
            tokens_remaining_desc: "unknown (adaptive)".to_string(),
            window_resets_desc: "unknown".to_string(),
            user_usage_rate_desc: "estimated from history".to_string(),
            cycle_budget_desc: "stay under 50k tokens".to_string(),
        };
        let active_sessions = *self.inner.active_user_sessions.read().await;
        let (system_prompt, directives) = ambient::prompt::prepare_ambient_system_prompt(
            &state,
            queue_items,
            &graph_health,
            &recent_sessions,
            &feedback_memories,
            &budget,
            active_sessions,
        );
        let initial_message = "Begin your ambient cycle. Use only the scheduled tasks listed in your instructions, assess memory graph health, and plan your work using the `todo` tool.".to_string();
        Ok((system_prompt, initial_message, directives))
    }

    pub(super) async fn run_cycle(
        &self,
        provider: &Arc<dyn Provider>,
    ) -> anyhow::Result<AmbientCycleResult> {
        self.run_cycle_with_visible_launcher(provider, config().ambient.visible, || {
            let jcode_bin =
                std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("jcode"));
            jcode_env::command("kitty")
                .args([
                    "--title",
                    "🤖 jcode ambient cycle",
                    "-e",
                    &jcode_bin.to_string_lossy(),
                    "ambient",
                    "run-visible",
                ])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
        })
        .await
    }

    pub(super) async fn run_cycle_with_visible_launcher<F>(
        &self,
        provider: &Arc<dyn Provider>,
        visible: bool,
        launch_visible: F,
    ) -> anyhow::Result<AmbientCycleResult>
    where
        F: FnOnce() -> std::io::Result<std::process::Child> + Send,
    {
        let mut manager = AmbientManager::new()?;
        let queue = manager.queue_mut();
        let claims = queue.claim_ambient(Utc::now())?;
        let result = self
            .execute_cycle(provider, queue, &claims, visible, launch_visible)
            .await;
        let error = match &result {
            Ok(result) if matches!(result.status, CycleStatus::Complete) => None,
            Ok(result) => Some(format!(
                "Ambient cycle ended {:?} after admission",
                result.status
            )),
            Err(error) => Some(format!("Ambient cycle failed: {error:#}")),
        };
        for claim in &claims {
            if let Err(error) = queue.finish_delivery(claim, error.clone()) {
                logging::error(&format!(
                    "Cannot settle ambient task {}: {error:#}",
                    claim.item.id
                ));
            }
        }
        result
    }

    async fn check_cycle_policy(&self) -> anyhow::Result<()> {
        let active = *self.inner.active_user_sessions.read().await;
        let status = AmbientState::load()?.status;
        anyhow::ensure!(ambient_allowed(&status), "Ambient mode is disabled");
        anyhow::ensure!(
            !(matches!(status, AmbientStatus::Paused { .. })
                || config().ambient.pause_on_active_session && active > 0),
            "Ambient mode is paused"
        );
        Ok(())
    }

    async fn execute_cycle(
        &self,
        provider: &Arc<dyn Provider>,
        queue: &mut ambient::ScheduledQueue,
        claims: &[ambient::DeliveryClaim],
        visible: bool,
        launch_visible: impl FnOnce() -> std::io::Result<std::process::Child> + Send,
    ) -> anyhow::Result<AmbientCycleResult> {
        let started_at = Utc::now();
        self.set_running_detail("gathering context");
        let items: Vec<_> = claims.iter().map(|claim| claim.item.clone()).collect();
        let (system_prompt, initial_message, directives) =
            self.build_cycle_context(provider, &items).await?;
        let admit =
            async |queue: &mut ambient::ScheduledQueue, visible: bool| -> anyhow::Result<()> {
                self.check_cycle_policy().await?;
                anyhow::ensure!(
                    queue.begin_deliveries(claims, visible)?,
                    "Scheduled tasks changed during preparation"
                );
                Ok(())
            };
        if visible {
            use ambient::VisibleCycleContext;
            self.set_running_detail("launching visible TUI");
            let context = VisibleCycleContext {
                system_prompt: system_prompt.clone(),
                initial_message: initial_message.clone(),
            };
            let remove_if_present = |path: std::path::PathBuf| match std::fs::remove_file(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
            remove_if_present(VisibleCycleContext::result_path()?)?;
            context.save()?;
            if let Err(error) = admit(queue, true).await {
                remove_if_present(VisibleCycleContext::context_path()?)?;
                return Err(error);
            }
            match self
                .run_cycle_visible(started_at, launch_visible, &directives)
                .await?
            {
                VisibleCycleOutcome::Completed(result) => return Ok(*result),
                VisibleCycleOutcome::FallBackHeadless => {
                    queue.undo_unstarted_deliveries(claims)?;
                    remove_if_present(VisibleCycleContext::context_path()?)?;
                }
            }
        }
        self.set_running_detail("setting up tools");
        let registry = tool::Registry::new(provider.clone()).await;
        registry.register_ambient_tools().await;
        let mut agent = Agent::new(provider.clone(), registry);
        agent.set_debug(true);
        agent.set_system_prompt(&system_prompt);
        let ambient_session_id = agent.session_id().to_string();
        self.set_running_detail("running agent");
        {
            let mut aq = self.inner.active_cycle.write().await;
            if let Err(error) = admit(queue, false).await {
                agent.mark_closed();
                return Err(error);
            }
            if let Err(error) = ambient::directives::consume_directives(&directives) {
                agent.mark_closed();
                queue.undo_unstarted_deliveries(claims)?;
                return Err(error);
            }
            ambient_tools::register_ambient_session(ambient_session_id.clone());
            ambient_tools::take_cycle_result();
            *aq = Some((
                ambient_session_id.clone(),
                agent.soft_interrupt_queue(),
                agent.graceful_shutdown_signal(),
            ));
        }
        let continuation = "You stopped unexpectedly without calling end_ambient_cycle. \
            If you are done with your work, call end_ambient_cycle with a summary of \
            what you accomplished and schedule your next wake. \
            If you are not done, continue what you were doing.";
        let mut check = async || -> anyhow::Result<()> {
            self.check_cycle_policy().await?;
            anyhow::ensure!(
                queue.claims_current(claims)?,
                "Scheduled tasks changed during execution"
            );
            Ok(())
        };
        let mut outcome = None;
        let mut interruption = None;
        for (attempt, message) in [initial_message.as_str(), continuation]
            .into_iter()
            .enumerate()
        {
            let signal = agent.graceful_shutdown_signal();
            let turn = agent.run_once_capture_with_display_role(message, None);
            tokio::pin!(turn);
            let result = loop {
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {
                        if let Err(error) = check().await {
                            interruption = Some(error.to_string());
                            signal.fire();
                            break turn.await;
                        }
                    }
                    result = &mut turn => break result,
                }
            };
            outcome = ambient_tools::take_cycle_result();
            match result {
                Ok(turn) if turn.interrupted && interruption.is_none() => {
                    interruption = Some("Ambient turn interrupted".into());
                }
                Err(error) => logging::warn(&format!("Ambient turn failed: {error:#}")),
                _ => {}
            }
            if attempt == 0 && outcome.is_none() && interruption.is_none() {
                self.set_running_detail("continuation turn");
            }
            // A short turn can finish between polls. Fence both completion and continuation.
            if interruption.is_none() {
                interruption = check().await.err().map(|error| error.to_string());
            }
            if interruption.is_some() || outcome.is_some() {
                break;
            }
        }
        *self.inner.active_cycle.write().await = None;
        self.leave_unread_messages(&agent);
        ambient_tools::unregister_ambient_session(&ambient_session_id);
        let conversation = Some(agent.export_conversation_markdown());
        agent.mark_closed();
        let (status, summary) = if let Some(reason) = interruption {
            (CycleStatus::Interrupted, reason)
        } else if let Some(result) = outcome {
            return Ok(AmbientCycleResult {
                started_at,
                ended_at: Utc::now(),
                conversation,
                ..result
            });
        } else {
            (
                CycleStatus::Incomplete,
                "Cycle ended without calling end_ambient_cycle (forced end after 2 attempts)"
                    .into(),
            )
        };
        logging::warn(&summary);
        Ok(AmbientCycleResult {
            summary,
            memories_modified: 0,
            compactions: 0,
            proactive_work: None,
            next_schedule: None,
            started_at,
            ended_at: Utc::now(),
            status,
            conversation,
        })
    }

    async fn run_cycle_visible<F>(
        &self,
        started_at: chrono::DateTime<Utc>,
        launch_visible: F,
        directives: &[ambient::UserDirective],
    ) -> anyhow::Result<VisibleCycleOutcome>
    where
        F: FnOnce() -> std::io::Result<std::process::Child> + Send,
    {
        use crate::ambient::VisibleCycleContext;
        logging::info("Ambient visible: spawning kitty with jcode TUI");
        match launch_visible() {
            Ok(mut child) => {
                if let Err(error) = ambient::directives::consume_directives(directives) {
                    logging::warn(&format!(
                        "Visible cycle launched but directives may repeat: {error:#}"
                    ));
                }
                self.set_running_detail("waiting for TUI cycle");
                let status = tokio::task::spawn_blocking(move || child.wait()).await?;
                match status {
                    Ok(s) => logging::info(&format!("Ambient visible: TUI exited with {}", s)),
                    Err(e) => logging::warn(&format!("Ambient visible: wait error: {}", e)),
                }
                if let Ok(result_path) = VisibleCycleContext::result_path()
                    && result_path.exists()
                    && let Ok(result) =
                        crate::storage::read_json::<AmbientCycleResult>(&result_path)
                {
                    if let Err(error) = std::fs::remove_file(&result_path)
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        logging::warn(&format!("Cannot remove ambient cycle result: {error}"));
                    }
                    return Ok(VisibleCycleOutcome::Completed(Box::new(
                        AmbientCycleResult {
                            started_at,
                            ended_at: Utc::now(),
                            ..result
                        },
                    )));
                }
                Ok(VisibleCycleOutcome::Completed(Box::new(
                    AmbientCycleResult {
                        summary: "Visible cycle ended (user closed window)".to_string(),
                        memories_modified: 0,
                        compactions: 0,
                        proactive_work: None,
                        next_schedule: None,
                        started_at,
                        ended_at: Utc::now(),
                        status: CycleStatus::Incomplete,
                        conversation: None,
                    },
                )))
            }
            Err(e) => {
                logging::warn(&format!(
                    "Ambient visible: failed to spawn kitty ({}), falling back to headless",
                    e
                ));
                Ok(VisibleCycleOutcome::FallBackHeadless)
            }
        }
    }
}

enum VisibleCycleOutcome {
    Completed(Box<AmbientCycleResult>),
    FallBackHeadless,
}
