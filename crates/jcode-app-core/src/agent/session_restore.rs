// Purpose: Restore an agent from a saved session with optional workspace override or deferred persistence.
// Invariants: Rebuild runtime history and account context before committing the restored session.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/serverless_route_safety_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency.rs
// ├── crates/jcode-app-core/src/agent_tests/desktop_selfdev.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// └── crates/jcode-app-core/src/agent_tests_credential_route_tests.rs
//! Restoring and persisting an agent session.

use super::*;

impl Agent {
    /// Restore a session by ID (loads from disk)
    pub fn restore_session(&mut self, session_id: &str) -> Result<SessionStatus> {
        self.restore_session_with_working_dir(session_id, None)
    }

    pub(crate) fn restore_session_with_working_dir(
        &mut self,
        session_id: &str,
        working_dir: Option<&str>,
    ) -> Result<SessionStatus> {
        self.restore_session_inner(session_id, working_dir, true)
    }

    /// Restore without persisting. The caller must call
    /// [`Self::persist_restored_session`] once it is off the latency-critical
    /// path: for sessions with multi-MB compaction state that save is a full
    /// snapshot rewrite (0.4-1.6s), and it used to delay the History reply.
    pub(crate) fn restore_session_deferring_save(
        &mut self,
        session_id: &str,
        working_dir: Option<&str>,
    ) -> Result<SessionStatus> {
        self.restore_session_inner(session_id, working_dir, false)
    }

    /// Persist state recorded by [`Self::restore_session_deferring_save`].
    pub(crate) fn persist_restored_session(&mut self) {
        let start = Instant::now();
        if let Err(err) = self.session.save() {
            logging::error(&format!(
                "Failed to persist resumed session state for {}: {}",
                self.session.id, err
            ));
        }
        logging::info(&format!(
            "[TIMING] restore_session deferred save: session={}, save={}ms",
            self.session.id,
            start.elapsed().as_millis()
        ));
    }

    pub(in crate::agent) fn restore_session_inner(
        &mut self,
        session_id: &str,
        working_dir: Option<&str>,
        persist: bool,
    ) -> Result<SessionStatus> {
        let restore_start = Instant::now();
        let restore_cpu_start = crate::server::thread_cpu_ms();
        let load_start = Instant::now();
        let execution_lock = if session_id == self.session.id {
            self.execution_lock.clone()
        } else {
            None
        };
        let execution_lock = match execution_lock {
            Some(lock) => lock,
            None => Session::lock_execution(session_id)?,
        };
        let mut session = Session::load_for_resume(session_id)?;
        let restores_default_model = session.model.is_none();
        let checked = session.needs_gateway_check()
            || session.parent_id.is_some() && session.retained_through.is_some();
        let candidate = if checked {
            let provider = self.provider_fork();
            crate::server::restore_fork_route(&mut session, provider.as_ref())?;
            Some(provider)
        } else {
            None
        };
        if let Some(working_dir) = working_dir {
            session.working_dir = Some(working_dir.to_string());
            session.refresh_initial_session_context_message();
        }
        let load_ms = load_start.elapsed().as_millis();
        logging::info(&format!(
            "Restoring session '{}' with {} messages, provider_session_id: {:?}, status: {}",
            session_id,
            session.messages.len(),
            session.provider_session_id,
            session.status.display()
        ));
        let previous_status = session.status.clone();

        let assign_start = Instant::now();
        // A failed load must leave the current Agent and its concurrency lease
        // alive. Close it only after the replacement is ready to install.
        // Reopening our own id keeps its execution owner. Saving a Closed
        // copy now would immediately invalidate the revision we just read.
        if self.session.id != session_id {
            self.mark_closed_for_replacement();
        }
        if let Some(provider) = candidate {
            self.provider = provider;
        }
        // Old profiled sessions may have an upstream additive-prompt snapshot.
        // Reset even when the new allowlist happens to match the old profile.
        let preserve_profile_compaction =
            !self.provider_conversation_reset_pending || self.preserve_compaction_on_provider_reset;
        let profile_reset_pending = self.provider_conversation_reset_pending
            || self.session.agent_profile.is_some()
            || session.agent_profile.is_some();
        if profile_reset_pending {
            session.provider_session_id = None;
        }
        self.provider_conversation_reset_pending = profile_reset_pending;
        // Restore provider_session_id for ordinary Claude CLI session resume.
        let close_ms = assign_start.elapsed().as_millis();
        self.provider_session_id = session.provider_session_id.clone();
        self.execution_lock = session.needs_execution_lock().then_some(execution_lock);
        let replaced_session = std::mem::replace(&mut self.session, session);
        drop(replaced_session);
        let swap_ms = assign_start.elapsed().as_millis() - close_ms;
        let lap = Instant::now();
        self.provider.set_session_id(&self.session.id);
        let provider_ms = lap.elapsed().as_millis();
        let lap = Instant::now();
        self.refresh_agents_md_snapshot();
        let agents_md_ms = lap.elapsed().as_millis();
        let lap = Instant::now();
        // shortcut: a worker's narrowing stays on this Agent if it later restores
        // an unrestricted session; fails closed, track per session if Agents get reused.
        crate::tool::policy::apply_tool_restriction(
            &mut self.allowed_tools,
            &mut self.disabled_tools,
            self.session.tool_restriction.as_ref(),
        );
        // Production caller: restore/reconnect re-enters the same immutable
        // grant path, so a child or successor cannot widen its tool ceiling.
        self._tool_policy_registration = crate::tool::register_session_tool_policy_with_grant(
            &self.session.id,
            self.allowed_tools.clone(),
            self.disabled_tools.clone(),
            Some(crate::tool::PolicyGrant::new(
                self.allowed_tools.clone(),
                self.disabled_tools.clone(),
            )),
        );
        crate::tool::install_creation_ceiling(
            &self.session.id,
            self.session.tool_allowlist.as_deref(),
        );
        self.restore_execution_policy()?;
        let policy_ms = lap.elapsed().as_millis();
        let assign_ms = assign_start.elapsed().as_millis();
        if assign_ms >= 50 {
            logging::info(&format!(
                "[TIMING] restore_session assign parts: session={session_id}, close={close_ms}ms, swap={swap_ms}ms, provider={provider_ms}ms, agents_md={agents_md_ms}ms, policy={policy_ms}ms"
            ));
        }

        let reset_start = Instant::now();
        self.reset_runtime_state_for_session_change();
        self.preserve_compaction_on_provider_reset =
            profile_reset_pending && preserve_profile_compaction;
        let restored_soft_interrupts = self.restore_persisted_soft_interrupts();
        let reset_ms = reset_start.elapsed().as_millis();

        let model_start = Instant::now();
        if !checked {
            self.restore_session_model_from_session();
        }
        self.restore_reasoning_effort_from_session();
        self.restore_account_pins_from_session();
        self.restored_default_model = restores_default_model.then(|| self.provider.model());
        let model_ms = model_start.elapsed().as_millis();

        let mark_active_start = Instant::now();
        // begin_concurrency_tracking writes the presence markers.
        self.session.mark_active_unregistered();
        self.begin_concurrency_tracking();
        let mark_active_ms = mark_active_start.elapsed().as_millis();
        self.sync_memory_dedup_state_from_session();

        logging::info(&format!(
            "restore_session: loaded session {} with {} messages, calling seed_compaction",
            session_id,
            self.session.messages.len()
        ));
        let compaction_start = Instant::now();
        self.seed_compaction_from_session();
        let compaction_ms = compaction_start.elapsed().as_millis();

        let env_snapshot_start = Instant::now();
        // The save just below persists this snapshot too.
        self.log_env_snapshot_unsaved("resume");
        let env_snapshot_ms = env_snapshot_start.elapsed().as_millis();
        self.fire_session_lifecycle_hook("session_start", "resume");

        let save_start = Instant::now();
        if persist && let Err(err) = self.session.save() {
            logging::error(&format!(
                "Failed to persist resumed session state for {}: {}",
                session_id, err
            ));
        }
        let save_ms = save_start.elapsed().as_millis();

        logging::info(&format!(
            "[TIMING] restore_session: session={}, messages={}, restored_soft_interrupts={}, load={}ms, assign={}ms, reset={}ms, model={}ms, mark_active={}ms, compaction={}ms, env_snapshot={}ms, save={}ms, total={}ms, cpu={:.0}ms",
            session_id,
            self.session.messages.len(),
            restored_soft_interrupts,
            load_ms,
            assign_ms,
            reset_ms,
            model_ms,
            mark_active_ms,
            compaction_ms,
            env_snapshot_ms,
            save_ms,
            restore_start.elapsed().as_millis(),
            crate::server::thread_cpu_ms() - restore_cpu_start,
        ));
        logging::info(&format!(
            "Session restored: {} messages in session",
            self.session.messages.len()
        ));
        Ok(previous_status)
    }
}
