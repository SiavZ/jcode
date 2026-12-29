// Purpose: Build Agent instances for new, provisional, child and resumed sessions, registering session tool policy and capturing AGENTS.md and skill snapshots.
// Invariants: Every Agent enters the Registry with a grant from its session tool ceiling, and provisional agents defer concurrency markers and telemetry until committed.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/inline_tail.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: std [runtime]
use super::*;

impl Agent {
    pub(super) fn refresh_agents_md_snapshot(&mut self) {
        let working_dir = self
            .session
            .working_dir
            .as_deref()
            .map(std::path::Path::new);
        self.agents_md_snapshot = crate::prompt::load_agents_md_files_from_dir(working_dir);
        self.refresh_prompt_skills_snapshot();
    }

    /// Re-capture the frozen skills list at session boundaries or before a new
    /// prompt after plugin registry changes, never during model/tool execution.
    pub(super) fn refresh_prompt_skills_snapshot(&mut self) {
        self.prompt_skills_snapshot = self.current_prompt_skill_infos();
        self.announced_skills = self
            .prompt_skills_snapshot
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        self.announced_skills_scan_index = 0;
    }

    pub(super) fn current_prompt_skill_infos(&self) -> Vec<crate::prompt::SkillInfo> {
        crate::skill_overrides::model_skill_infos(&self.current_skills_snapshot())
    }

    pub(super) fn build_base(
        provider: Arc<dyn Provider>,
        registry: Registry,
        mut session: Session,
        mut allowed_tools: Option<HashSet<String>>,
        mut disabled_tools: HashSet<String>,
    ) -> Self {
        session.fence_execution_copy();
        crate::tool::policy::apply_tool_restriction(
            &mut allowed_tools,
            &mut disabled_tools,
            session.tool_restriction.as_ref(),
        );
        // A selected profile may come from an older additive-prompt release.
        // Never resume an upstream session that may still contain those files.
        let profile_reset_pending = session.agent_profile.is_some();
        if profile_reset_pending {
            session.provider_session_id = None;
        }
        let t = Instant::now();
        provider.set_session_id(&session.id);
        let skills = SkillRegistry::shared_snapshot();
        let skills_ms = t.elapsed().as_millis();
        let tool_config = &crate::config::config().tools;
        let working_dir = session.working_dir.as_deref().map(std::path::Path::new);
        let t = Instant::now();
        let agents_md_snapshot = crate::prompt::load_agents_md_files_from_dir(working_dir);
        let agents_md_ms = t.elapsed().as_millis();
        let initial_provider_model = provider.model();
        // Production caller: every Agent, including delegated child Agents, enters
        // Registry with a grant derived from its session tool ceiling. Reconnects
        // are attenuated by the policy module before replacing the registration.
        let tool_policy_registration = crate::tool::register_session_tool_policy_with_grant(
            &session.id,
            allowed_tools.clone(),
            disabled_tools.clone(),
            Some(crate::tool::PolicyGrant::new(
                allowed_tools.clone(),
                disabled_tools.clone(),
            )),
        );
        crate::tool::install_creation_ceiling(&session.id, session.tool_allowlist.as_deref());
        let mut agent = Self {
            execution_lock: None,
            turn_ownership: Default::default(),
            restored_default_model: None,
            provider,
            registry,
            skills,
            session,
            auto_poke_guard: Default::default(),
            active_skill: None,
            allowed_tools,
            disabled_tools,
            _tool_policy_registration: tool_policy_registration,
            mcp_tools_mode: tool_config.mcp_tools,
            provider_session_id: None,
            provider_conversation_reset_pending: profile_reset_pending,
            preserve_compaction_on_provider_reset: profile_reset_pending,
            last_upstream_provider: None,
            last_connection_type: None,
            last_status_detail: None,
            observed_account_pins: std::collections::BTreeMap::new(),
            pending_account_notices: Vec::new(),
            turn_delivery: None,
            claude_transient: Vec::new(),
            input_owner: String::new(),
            deliveries: Default::default(),
            pending_alerts: Vec::new(),
            tool_call_ids: HashSet::new(),
            tool_result_ids: HashSet::new(),
            tool_output_scan_index: 0,
            soft_interrupt_queue: Arc::new(std::sync::Mutex::new(Vec::new())),
            background_tool_signal: InterruptSignal::new(),
            graceful_shutdown: InterruptSignal::new(),
            cache_tracker: CacheTracker::new(),
            kv_cache_monitor: Default::default(),
            last_usage: TokenUsage::default(),
            locked_tools: None,
            mcp_late_register_resolved: false,
            last_recovery_compaction: None,
            last_turn_no_reply: false,
            locked_tools_native_deferred: false,
            announced_mcp_tools: HashSet::new(),
            announced_mcp_scan_index: 0,
            announced_mcp_problems: HashSet::new(),
            mcp_problems_checked_at: None,
            agents_md_snapshot,
            prompt_skills_snapshot: Vec::new(),
            announced_skills: HashSet::new(),
            announced_skills_scan_index: 0,
            memory_enabled: crate::config::config().features.memory,
            rewind_undo_snapshot: None,
            stdin_request_tx: None,
            ask_user_enabled: false,
            provider_runtime_state: ProviderRuntimeState::observed(initial_provider_model),
            inline_output_tap: false,
            inline_tail: inline_tail::InlineTailBuffer::default(),
            transcript_telemetry_sent: false,
            telemetry_session_deferred: false,
            reasoning_effort_user_override: false,
            jarvis_default_effort_applied: false,
            hosted_jarvis: None,
            concurrency_session: None,
        };
        let t = Instant::now();
        agent.refresh_prompt_skills_snapshot();
        logging::info(&format!(
            "[TIMING] agent build_base: skills={skills_ms}ms, agents_md={agents_md_ms}ms, prompt_skills={}ms",
            t.elapsed().as_millis()
        ));
        agent
    }

    pub(super) fn current_skills_snapshot(&self) -> Arc<SkillRegistry> {
        // Global skills come from the process-wide shared registry; the
        // project-local overlay is composed fresh from this session's
        // workspace root so per-repo skills are session-scoped, immediately
        // visible, and never leak across sessions (issue #457).
        let global = self
            .registry
            .skills()
            .try_read()
            .map(|skills| Arc::new(skills.clone()))
            .unwrap_or_else(|_| self.skills.clone());
        let working_dir = self
            .session
            .working_dir
            .as_deref()
            .map(std::path::Path::new);
        Arc::new(SkillRegistry::effective_for_working_dir(
            &global,
            working_dir,
        ))
    }

    pub fn available_skill_names(&self) -> Vec<String> {
        self.current_skills_snapshot()
            .list()
            .iter()
            .map(|skill| skill.name.clone())
            .collect()
    }

    pub fn new(provider: Arc<dyn Provider>, registry: Registry) -> Self {
        Self::new_with_initial_working_dir(provider, registry, None)
    }

    pub(crate) fn new_with_initial_working_dir(
        provider: Arc<dyn Provider>,
        registry: Registry,
        working_dir: Option<&str>,
    ) -> Self {
        Self::new_with_initial_ownership(provider, registry, working_dir, None, true, true)
    }

    /// A connection may only be a viewer attaching to an existing Agent.
    /// Do not count its provisional session before that choice is resolved.
    pub(crate) fn new_provisional_with_initial_working_dir(
        provider: Arc<dyn Provider>,
        registry: Registry,
        working_dir: Option<&str>,
    ) -> Self {
        Self::new_with_initial_ownership(provider, registry, working_dir, None, false, true)
    }

    #[cfg(test)]
    pub(crate) fn new_with_parent_and_initial_working_dir(
        provider: Arc<dyn Provider>,
        registry: Registry,
        working_dir: Option<&str>,
        parent_id: Option<String>,
    ) -> Self {
        Self::new_with_initial_ownership(provider, registry, working_dir, parent_id, true, true)
    }

    /// Construct a child but leave `session_start` to the caller. Swarm
    /// workers register their hook
    /// identity after construction, so the caller fires the hook with
    /// [`Self::fire_session_start_hook`] once the identity is in place.
    pub(crate) fn new_with_parent_deferred_start_hook(
        provider: Arc<dyn Provider>,
        registry: Registry,
        working_dir: Option<&str>,
        parent_id: Option<String>,
    ) -> Self {
        Self::new_with_initial_ownership(provider, registry, working_dir, parent_id, true, false)
    }

    /// Fire the `session_start` hook deferred at construction.
    pub(crate) fn fire_session_start_hook(&self) {
        self.fire_session_lifecycle_hook("session_start", "create");
    }

    pub(super) fn new_with_initial_ownership(
        provider: Arc<dyn Provider>,
        registry: Registry,
        working_dir: Option<&str>,
        parent_id: Option<String>,
        track_concurrency: bool,
        fire_start_hook: bool,
    ) -> Self {
        let start = Instant::now();
        let mut marks: Vec<(&'static str, u128)> = Vec::with_capacity(10);
        let mut lap = Instant::now();
        let mut mark = |name: &'static str, lap: &mut Instant| {
            marks.push((name, lap.elapsed().as_millis()));
            *lap = Instant::now();
        };
        let tool_selection = crate::config::config().tools.selection();
        let mut session = Session::create(parent_id, None);
        if let Some(working_dir) = working_dir {
            session.working_dir = Some(working_dir.to_string());
        }
        mark("session", &mut lap);
        let mut agent = Self::build_base(
            provider,
            registry,
            session,
            tool_selection.allowed_tools,
            tool_selection.disabled_tools,
        );
        mark("build_base", &mut lap);
        // activate_concurrency_tracking writes the presence markers when the
        // session is committed. A provisional agent replaced by a resumed
        // session never touches the marker files.
        agent.session.mark_active_unregistered();
        mark("mark_active", &mut lap);
        agent.session.model = Some(agent.provider_model());
        agent.session.provider_key = agent.provider_key_for_new_session();
        agent.session.capture_route(agent.provider.as_ref());
        agent.reconcile_explicit_provider_pin_route();
        mark("provider", &mut lap);
        // A provisional Agent is usually replaced by a resumed session (every
        // reconnect after a reload), so do not fork the git/hardware probes
        // for its context message until it actually becomes the session.
        if track_concurrency {
            agent.session.ensure_initial_session_context_message();
        }
        mark("context_msg", &mut lap);
        agent.seed_compaction_from_session();
        mark("compaction", &mut lap);
        agent.log_env_snapshot("create");
        mark("env_snapshot", &mut lap);
        if fire_start_hook {
            agent.fire_session_lifecycle_hook("session_start", "create");
        }
        if track_concurrency {
            agent.activate_concurrency_tracking();
        }
        mark("hooks_concurrency", &mut lap);
        let breakdown = marks
            .iter()
            .map(|(name, ms)| format!("{name}={ms}ms"))
            .collect::<Vec<_>>()
            .join(", ");
        logging::info(&format!("[TIMING] agent_new breakdown: {breakdown}"));
        let setup_ms = start.elapsed().as_millis();
        let telemetry_start = Instant::now();
        if track_concurrency {
            agent.begin_telemetry_session();
        } else {
            agent.telemetry_session_deferred = true;
        }
        logging::info(&format!(
            "[TIMING] agent_new: setup={}ms, telemetry={}ms, total={}ms",
            setup_ms,
            telemetry_start.elapsed().as_millis(),
            start.elapsed().as_millis(),
        ));
        agent
    }

    #[cfg(test)]
    pub fn new_with_session(
        provider: Arc<dyn Provider>,
        registry: Registry,
        session: Session,
        allowed_tools: Option<HashSet<String>>,
    ) -> Self {
        Self::try_new_with_session(provider, registry, session, allowed_tools).unwrap()
    }

    pub(super) fn ensure_execution_owner(&mut self) -> Result<()> {
        (|| {
            if self.execution_lock.is_none() && self.session.needs_execution_lock() {
                self.execution_lock = Some(Session::lock_execution(&self.session.id)?);
            }
            anyhow::ensure!(
                !self.session.relay_storage_changed(),
                "Saved session changed. Reopen before sending."
            );
            Ok(())
        })()
        .map_err(crate::session::SessionSaveError::wrap)
    }

    pub fn try_new_with_session(
        provider: Arc<dyn Provider>,
        registry: Registry,
        session: Session,
        allowed_tools: Option<HashSet<String>>,
    ) -> Result<Self> {
        let execution_lock = session
            .persisted_execution_copy()
            .then(|| Session::lock_execution(&session.id))
            .transpose()?;
        anyhow::ensure!(
            !session.relay_storage_changed(),
            "Session changed before attachment"
        );
        let checked = session.needs_gateway_check();
        if checked {
            session.restore_gateway(provider.as_ref())?;
        }
        let tool_selection = if let Some(allowed_tools) = allowed_tools {
            crate::config::ToolSelection {
                allowed_tools: Some(allowed_tools),
                disabled_tools: HashSet::new(),
            }
        } else {
            crate::config::config().tools.selection()
        };
        let mut agent = Self::build_base(
            provider,
            registry,
            session,
            tool_selection.allowed_tools,
            tool_selection.disabled_tools,
        );
        agent.execution_lock = execution_lock;
        // begin_concurrency_tracking below writes the presence markers.
        agent.session.mark_active_unregistered();
        if agent.session.provider_key.is_none() {
            agent.session.provider_key = agent.provider_key_for_new_session();
        }
        if !checked {
            agent.restore_session_model_from_session();
        }
        agent.restore_reasoning_effort_from_session();
        agent.restore_account_pins_from_session();
        agent.session.ensure_initial_session_context_message();
        agent.sync_memory_dedup_state_from_session();
        agent.seed_compaction_from_session();
        if agent.execution_lock.is_none()
            && agent.session.needs_execution_lock()
            && crate::session::session_exists(agent.session_id())
        {
            // A provisional session bearing an existing id cannot write over
            // the published owner before admission has been decided.
            agent.log_env_snapshot_unsaved("attach");
        } else {
            agent.log_env_snapshot("attach");
        }
        agent.fire_session_lifecycle_hook("session_start", "attach");
        agent.begin_concurrency_tracking();
        crate::telemetry::begin_session_with_parent(
            agent.provider.name(),
            &agent.provider.model(),
            agent.session.parent_id.clone(),
            false,
        );
        Ok(agent)
    }

    /// Synchronize the remote client's selected skill, accepting only names
    /// present in the daemon's own registry snapshot.
    pub(crate) fn set_remote_active_skill(&mut self, active_skill: Option<String>) -> bool {
        let skills = self.current_skills_snapshot();
        let recognized = active_skill
            .as_ref()
            .is_none_or(|name| skills.get(name).is_some());
        let next = active_skill.filter(|name| skills.get(name).is_some());
        if next != self.active_skill {
            self.active_skill = next;
            self.announce_active_skill();
        }
        recognized
    }

    /// Record the newly active skill's instructions as a hidden transcript
    /// message. The system prompt stays byte-identical across skill changes.
    pub(crate) fn announce_active_skill(&mut self) {
        let Some(name) = self.active_skill.clone() else {
            return;
        };
        let skills = self.current_skills_snapshot();
        let Some(skill) = skills.get(&name) else {
            return;
        };
        let text = format!(
            "<system-reminder>\n# Active Skill\n\n{}\n</system-reminder>",
            skill.get_prompt().trim()
        );
        self.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
            Some(StoredDisplayRole::System),
        );
        self.persist_session_best_effort("active skill announcement");
    }
}
