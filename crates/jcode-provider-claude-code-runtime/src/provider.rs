// Purpose: Expose session completion, catalog routes, native tasks, account binding and one-shot usage through Provider.
// Invariants: Share state only with the active turn and retire the previous child when resetting a session.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: claude [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/file_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/follow_up.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/profile_sources.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/replay.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/rewind.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/history_continuity/mod.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/host_file_rewind.rs
// └── crates/jcode-provider-claude-code-runtime/tests/sidecar.rs
use super::*;

/// One-shot (`complete_simple`) deadline.
const ONESHOT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[async_trait]
impl Provider for ClaudeCodeProvider {
    fn set_host_tool_executor_available(&self, available: bool) {
        self.host_tool_executor.store(available, Ordering::Release);
    }

    async fn reset_conversation_state(&self) -> Result<()> {
        let _turn_guard = self.turn_lock.lock().await;
        let mut state = self.state.lock().await;
        let child = state.child.take();
        state.resume_id = None;
        state.seeded = false;
        // The Agent may still supply the last SessionId it observed. It must
        // never resurrect the discarded branch, even after this child exits.
        state.hint_spent = true;
        let tokens = self.wake_tokens.lock();
        tokens.unwrap_or_else(|p| p.into_inner()).take_restored();
        if let Some(child) = child {
            jcode_base::logging::info("Claude Code: conversation reset, stopping the CLI");
            self.retire_child(&child).await;
        }
        let mut results = self.result_rx.lock().await;
        while results.try_recv().is_ok() {}
        Ok(())
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let cwd =
            prompt::working_dir_from_system(system).or_else(|| match std::env::current_dir() {
                Ok(dir) => Some(dir),
                Err(error) => {
                    jcode_base::logging::debug(&format!(
                        "Claude Code working directory unavailable: {error}"
                    ));
                    None
                }
            });
        let system = prompt::append_system_prompt(system);
        let (tx, rx) = mpsc::channel(256);
        let this = self.fork_shared();
        // Taken: a later request made without a queue must not swallow steers.
        let steer_queue = self
            .steer_queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let messages = messages.to_vec();
        let tools = tools.to_vec();
        let resume = resume_session_id.map(str::to_string);
        // The turn may start the child, which must get the requesting client's lane env.
        tokio::spawn(jcode_base::hooks::inherit_client_terminal_env(async move {
            this.run_turn(messages, tools, cwd, resume, system, steer_queue, tx)
                .await;
        }));
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        PROVIDER_NAME
    }

    fn display_name(&self) -> String {
        "Claude Code".into()
    }

    fn model(&self) -> String {
        read(&self.model)
    }

    fn active_auth_method_label(&self) -> Option<&'static str> {
        Some("Claude Code CLI")
    }

    fn supports_image_input(&self) -> bool {
        true
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let model = settings::normalize_model_id(model);
        if model.is_empty() {
            bail!("Model id is empty");
        }
        settings::refuse_account_in_model_id(&self.settings(), &model)?;
        write(&self.model, model);
        Ok(())
    }

    fn available_models(&self) -> Vec<&'static str> {
        probe::FALLBACK_MODELS.to_vec()
    }

    fn available_models_display(&self) -> Vec<String> {
        self.models_for(&self.active_instance())
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        jcode_base::provider::claude_code_routes_for(&self.settings(), |instance| {
            self.models_for(instance)
                .into_iter()
                .map(|model| settings::normalize_model_id(&model))
                .filter(|model| !model.is_empty())
                .collect()
        })
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.available_models_display()
    }

    async fn prefetch_models(&self) -> Result<()> {
        self.discover_models(false).await
    }

    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        self.discover_models(true).await?;
        Ok(summarize_model_catalog_refresh(
            before_models,
            self.available_models_display(),
            before_routes,
            self.model_routes(),
        ))
    }

    fn reasoning_effort(&self) -> Option<String> {
        read(&self.effort)
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        let trimmed = effort.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
            write(&self.effort, None);
            return Ok(());
        }
        if settings::map_effort(trimmed).is_none() {
            bail!(
                "Unsupported Claude Code effort '{trimmed}'. Use one of: {}",
                settings::CLAUDE_EFFORTS.join(", ")
            );
        }
        write(&self.effort, Some(trimmed.to_ascii_lowercase()));
        Ok(())
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        settings::CLAUDE_EFFORTS.to_vec()
    }

    fn handles_tools_internally(&self) -> bool {
        true
    }

    fn uses_own_system_prompt(&self) -> bool {
        true
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        (kind == AccountProviderKind::ClaudeCode)
            .then(|| self.pin.get())
            .flatten()
    }

    fn set_account_pin(&self, kind: AccountProviderKind, pin: Option<AccountPin>) -> Result<()> {
        if kind != AccountProviderKind::ClaudeCode {
            bail!("Claude Code only manages Claude Code instances");
        }
        if let Some(pin) = pin.as_ref()
            && self.settings().instance(&pin.label).is_none()
        {
            bail!(
                "No Claude Code instance '{}' configured. Known instances: {}",
                pin.label,
                self.instances()
                    .into_iter()
                    .map(|i| i.id)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        // The next turn notices the instance change and restarts the child
        // under the new CLAUDE_CONFIG_DIR.
        self.pin.set(pin);
        Ok(())
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        if kind != AccountProviderKind::ClaudeCode {
            return None;
        }
        self.pin
            .resolved_label()
            .or_else(|| Some(self.active_instance().id))
    }

    fn serving_oauth_account_label(&self) -> Option<String> {
        self.active_instance().jcode_account
    }

    fn supports_compaction(&self) -> bool {
        // Claude Code compacts its own transcript.
        false
    }

    fn context_window(&self) -> usize {
        jcode_provider_core::context_limit_for_model(&self.model())
            .unwrap_or(jcode_provider_core::DEFAULT_CONTEXT_LIMIT)
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.fork_inner())
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.result_tx.clone())
    }

    fn bind_session(&self, session_id: &str) {
        *self.jcode_session.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(session_id.to_string());
    }

    fn bind_session_context(&self, context: &jcode_provider_core::SessionLaunchContext) {
        *self
            .session_context
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = context.clone();
    }

    fn set_soft_interrupt_queue(&self, queue: jcode_agent_runtime::SoftInterruptQueue) {
        *self.steer_queue.lock().unwrap_or_else(|p| p.into_inner()) = Some(queue);
    }

    fn bind_tool_approval(&self, binding: jcode_provider_core::ToolApprovalBinding) {
        *self.tool_approval.lock().unwrap_or_else(|p| p.into_inner()) = binding;
    }

    fn enforces_planning_mode(&self) -> bool {
        true
    }

    fn offers_todo_tool(&self) -> bool {
        control::is_exposed_tool("todo")
    }

    async fn native_tasks(&self) -> Result<Vec<jcode_provider_core::ProviderTask>> {
        let child = self
            .control_child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(std::sync::Weak::upgrade);
        Ok(child.map_or_else(Vec::new, |child| child.tasks.snapshot()))
    }

    async fn stop_native_task(&self, task_id: &str, run_id: &str) -> Result<()> {
        let child = self
            .control_child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| anyhow!("Claude Code is not running"))?;
        let task = child
            .tasks
            .snapshot()
            .into_iter()
            .find(|task| task.task_id == task_id)
            .ok_or_else(|| anyhow!("Task does not belong to this Claude Code session"))?;
        if run_id.is_empty() {
            bail!("Claude Code did not report this task run identity; ask the parent to stop it")
        }
        if task.run_id != run_id {
            bail!("This task has started another run; refresh before stopping it")
        }
        if !task.is_running() {
            return Ok(());
        }
        child
            .control(
                serde_json::json!({"subtype":"stop_task", "task_id":task_id}),
                Duration::from_secs(10),
            )
            .await?;
        child.tasks.stopped(task_id, &task.run_id);
        Ok(())
    }

    fn is_stale_wake(&self, text: &str) -> bool {
        let (stale, unfinished) = {
            let tokens = self.wake_tokens.lock().unwrap_or_else(|p| p.into_inner());
            (tokens.is_stale(text), tokens.is_unfinished(text))
        };
        if !stale || !unfinished {
            return stale;
        }
        // The next turn replaces a child of another account or login, or a dead
        // one. What a turn left unfinished there is then lost, not spent.
        let child = self
            .control_child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(std::sync::Weak::upgrade);
        child.is_some_and(|child| child.is_alive() && self.keeps_login(&child))
    }

    fn take_back_wake(&self, text: &str) {
        let mut tokens = self.wake_tokens.lock().unwrap_or_else(|p| p.into_inner());
        tokens.take_back(text);
    }

    async fn complete_simple(&self, prompt_text: &str, system: &str) -> Result<String> {
        self.complete_simple_with_usage(prompt_text, system)
            .await
            .map(|(text, _)| text)
    }

    async fn complete_simple_with_usage(
        &self,
        prompt_text: &str,
        system: &str,
    ) -> Result<(String, SimpleCompletionUsage)> {
        let instance = settings::with_account_token(self.active_instance()).await?;
        let requested_model = self.model();
        let model = settings::normalize_model_id(&requested_model);
        let mut command = jcode_env::tokio_command(self.binary());
        command
            .args(settings::build_oneshot_argv(&model, system))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        settings::apply_instance_env(&mut command, &instance);
        let output = tokio::time::timeout(ONESHOT_TIMEOUT, async {
            use tokio::io::AsyncWriteExt;
            let mut child = command.spawn().context("start Claude Code")?;
            let mut stdin = child.stdin.take().context("Claude Code stdin")?;
            stdin.write_all(prompt_text.as_bytes()).await?;
            drop(stdin);
            child.wait_with_output().await.map_err(anyhow::Error::from)
        })
        .await
        .map_err(|_| anyhow!("Claude Code one-shot request timed out"))??;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let value: Value = serde_json::from_str(stdout.trim()).with_context(|| {
            format!(
                "Claude Code returned no JSON result: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
        })?;
        let counters = &value["usage"];
        let resolved_model = value
            .get("modelUsage")
            .and_then(Value::as_object)
            .filter(|models| models.len() == 1)
            .and_then(|models| models.keys().next())
            .filter(|model| !model.trim().is_empty())
            .cloned();
        let usage = SimpleCompletionUsage {
            request_provider: Some(PROVIDER_NAME.to_string()),
            // Claude Code reports Messages counters: input excludes cache.
            input_includes_cache: Some(false),
            rolled_back_attempts: Vec::new(),
            requested_model: Some(requested_model.clone()),
            resolved_model,
            input_tokens: counters.get("input_tokens").and_then(Value::as_u64),
            output_tokens: counters.get("output_tokens").and_then(Value::as_u64),
            cache_read_input_tokens: counters
                .get("cache_read_input_tokens")
                .and_then(Value::as_u64),
            cache_creation_input_tokens: counters
                .get("cache_creation_input_tokens")
                .and_then(Value::as_u64),
        };
        let result = (|| -> Result<String> {
            if value.get("is_error").and_then(Value::as_bool) == Some(true) {
                let detail = value
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error");
                if value.get("api_error_status").and_then(Value::as_u64) == Some(401) {
                    bail!(
                        "Claude Code could not authenticate. Run `{}` and try again.",
                        self.login_hint(&instance)
                    );
                }
                bail!("Claude Code error: {detail}");
            }
            if !output.status.success() {
                bail!(
                    "Claude Code exited with {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }
            if jcode_provider_core::is_guardrail_stop_reason(
                value.get("stop_reason").and_then(Value::as_str),
            ) {
                bail!("Claude Code simple completion stopped by provider guardrail");
            }
            value
                .get("result")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .context("Claude Code returned no text result")
        })();
        match result {
            Ok(text) => Ok((text, usage)),
            Err(error) => {
                Err(
                    SimpleCompletionError::new(error, usage, PROVIDER_NAME.into(), requested_model)
                        .into(),
                )
            }
        }
    }
}

impl ClaudeCodeProvider {
    /// Clone sharing all session state (used to move the turn into a task).
    fn fork_shared(&self) -> Self {
        Self {
            settings: self.settings.clone(),
            live: self.live,
            model: self.model.clone(),
            effort: self.effort.clone(),
            pin: self.pin.clone(),
            state: self.state.clone(),
            control_child: self.control_child.clone(),
            turn_lock: self.turn_lock.clone(),
            result_tx: self.result_tx.clone(),
            result_rx: self.result_rx.clone(),
            rate_limits: self.rate_limits.clone(),
            jcode_session: self.jcode_session.clone(),
            wake_tokens: self.wake_tokens.clone(),
            host_tool_executor: self.host_tool_executor.clone(),
            session_context: self.session_context.clone(),
            tool_approval: self.tool_approval.clone(),
            steer_queue: self.steer_queue.clone(),
        }
    }
}
