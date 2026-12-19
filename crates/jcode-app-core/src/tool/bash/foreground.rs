// Purpose: Run a foreground shell command, collecting output and promoting it to a background task when it outlives the foreground timeout or a reload.
// Invariants: A command past its timeout keeps running as a background task instead of being killed, and a call already adopted by a handoff is never promoted a second time.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_output.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/sandbox.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
use super::*;

impl BashTool {
    pub(super) async fn execute_foreground(
        &self,
        params: &BashInput,
        ctx: &ToolContext,
        sandbox: Option<&SandboxPlan>,
    ) -> Result<ToolOutput> {
        #[cfg(unix)]
        if self.supports_reload_persistence(ctx) {
            return self
                .execute_reload_persistable_foreground(params, ctx, sandbox)
                .await;
        }

        let timeout_ms = params.timeout.unwrap_or(DEFAULT_TIMEOUT_MS).min(600000);
        let timeout_duration = Duration::from_millis(timeout_ms);

        let mut command = build_contained_shell_command(&params.command, sandbox);
        command.envs(cloud_command_environment(ctx.working_dir.as_deref())?);
        command.envs(crate::session_env::session_env(&ctx.session_id));
        crate::hooks::apply_current_client_terminal_env(command.as_std_mut());
        command
            .env("JCODE_SESSION_ID", &ctx.session_id)
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(ref dir) = ctx.working_dir {
            command.current_dir(dir);
        }
        let mut child = command.spawn()?;
        // A remote Cancel drops this future without a local manager to stop descendants.
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupKillGuard::new(child.id());
        // Cancelling the task that adopts this call stops the shell's group.
        let process = child
            .id()
            .map(crate::background::ToolHandoff::track_current_process);
        // A timeout promotion adopts this call under its own handoff, so
        // cancelling that task stops the shell's group too.
        let promotion = std::sync::Arc::new(crate::background::ToolHandoff::default());
        let promoted_process = child.id().map(|pid| promotion.track_process(pid));

        let stdin_handle = child.stdin.take();
        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();

        // Owned copies so the work can outlive this call if it is promoted to a
        // background task on timeout.
        let title = params
            .intent
            .clone()
            .unwrap_or_else(|| params.command.clone());
        let title_for_work = title.clone();
        // Track progress parsed from output so a timeout promotion starts the
        // background task at the real percentage instead of 0%.
        let promoted_progress = std::sync::Arc::new(PromotedCommandProgress::default());
        let stdout_progress = std::sync::Arc::clone(&promoted_progress);
        let stderr_progress = std::sync::Arc::clone(&promoted_progress);

        // Run the command (read stdout/stderr, service stdin, wait for exit) in a
        // dedicated task so that, if it exceeds the foreground timeout, we can hand
        // the still-running task off to the background manager instead of killing it.
        let unguarded_work_handle: tokio::task::JoinHandle<Result<ToolOutput>> =
            tokio::spawn(async move {
                let _process = (process, promoted_process);
                let stdout_task = tokio::spawn(collect_output_reporting_progress(
                    stdout_handle,
                    stdout_progress,
                ));

                let stderr_task = tokio::spawn(collect_output_reporting_progress(
                    stderr_handle,
                    stderr_progress,
                ));

                // Commands are always non-interactive: stdin is /dev/null, so
                // anything that reads it gets EOF immediately.
                drop(stdin_handle);

                let status = child.wait().await?;

                let stdout = stdout_task.await.unwrap_or_default();
                let stderr = stderr_task.await.unwrap_or_default();
                #[cfg(unix)]
                process_group_guard.disarm();

                let mut output = String::new();
                if !stdout.is_empty() {
                    output.push_str(&stdout);
                }
                if !stderr.is_empty() {
                    if !output.is_empty() {
                        output.push('\n');
                    }
                    output.push_str(&stderr);
                }
                Ok(command_tool_output(output, status.code()).with_title(title_for_work))
            });
        // Aborted when this call is dropped (a cancelled handoff), so the
        // `kill_on_drop` child dies with it; a timeout promotion detaches it.
        let mut work_handle = tokio_util::task::AbortOnDropHandle::new(unguarded_work_handle);

        let result = match crate::background::ToolHandoff::current_owner() {
            Some(owner) if owner.requested_handoff_available() => {
                tokio::time::timeout(timeout_duration, &mut work_handle).await
            }
            Some(_) => Ok((&mut work_handle).await),
            None => tokio::time::timeout(timeout_duration, &mut work_handle).await,
        };
        let join_result = match result {
            Ok(join_result) => join_result,
            // The background task that adopted this call reports the real
            // exit; promoting again would make one shell two tasks.
            Err(_)
                if crate::background::ToolHandoff::request_handoff()
                    || crate::background::ToolHandoff::current_handed_off() =>
            {
                (&mut work_handle).await
            }
            Err(_) => {
                // Timed out, but the command is still running. Instead of killing
                // it, promote it to a background task so it keeps running, renders
                // as a background-task card, and the agent is told where to find it.
                let display_name =
                    summarize_background_command(params.intent.as_deref(), &params.command);
                let info = crate::background::global()
                    .adopt_handoff(
                        Some(promotion),
                        "bash",
                        Some(display_name.clone()),
                        &ctx.session_id,
                        params.notify,
                        params.wake(),
                        work_handle.detach(),
                    )
                    .await;
                // Route progress parsed from the still-running command's output
                // to the new background task, including any update seen before
                // promotion, so the task row shows real progress from the start.
                promoted_progress.attach_task(&info.task_id).await;

                let output = format!(
                    "Command exceeded the foreground timeout after {:.1}s and is continuing in background (not killed).\n\n\
                     Task ID: {}\n\
                     Name: {}\n\
                     Output file: {}\n\
                     Status file: {}\n\n\
                     {}\n\
                     {BACKGROUND_WAIT_GUIDANCE}\n\n\
                     The command is still running; do not rerun it unless you intentionally want a second copy.\n\
                     If you expected it to finish quickly and it did not, the `timeout` parameter is in MILLISECONDS; pass a larger value or omit it.",
                    timeout_ms as f64 / 1000.0,
                    info.task_id,
                    display_name,
                    info.output_file.display(),
                    info.status_file.display(),
                    crate::tool::background_delivery_notice(params.wake()),
                );

                return Ok(ToolOutput::new(output)
                    .with_title(title)
                    .with_metadata(json!({
                        "background": true,
                        "task_id": info.task_id,
                        "display_name": display_name,
                        "output_file": info.output_file.to_string_lossy(),
                        "status_file": info.status_file.to_string_lossy(),
                        "timeout_promoted": true,
                        "foreground_timeout_ms": timeout_ms,
                    })));
            }
        };
        match join_result {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(anyhow::anyhow!("Command failed: {}", e)),
            Err(join_err) => Err(anyhow::anyhow!("Command task panicked: {}", join_err)),
        }
    }

    #[cfg(unix)]
    fn supports_reload_persistence(&self, ctx: &ToolContext) -> bool {
        matches!(
            ctx.execution_mode,
            crate::tool::ToolExecutionMode::AgentTurn
        ) && ctx.stdin_request_tx.is_none()
            && ctx.graceful_shutdown_signal.is_some()
    }

    #[cfg(unix)]
    async fn execute_reload_persistable_foreground(
        &self,
        params: &BashInput,
        ctx: &ToolContext,
        sandbox: Option<&SandboxPlan>,
    ) -> Result<ToolOutput> {
        let timeout_ms = params.timeout.unwrap_or(DEFAULT_TIMEOUT_MS).min(600000);
        let timeout_duration = Duration::from_millis(timeout_ms);
        let started_at = Utc::now().to_rfc3339();
        let started = Instant::now();
        let manager = crate::background::global();
        let info = manager.reserve_task_info();
        let display_name = summarize_background_command(params.intent.as_deref(), &params.command);

        let mut cmd = build_detached_shell_wrapper(&params.command, sandbox);
        cmd.envs(cloud_command_environment(ctx.working_dir.as_deref())?);
        cmd.envs(crate::session_env::session_env(&ctx.session_id));
        crate::hooks::apply_current_client_terminal_env(&mut cmd);
        cmd.env("JCODE_SESSION_ID", &ctx.session_id);
        let stdout = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&info.output_file)?;
        let stderr = stdout.try_clone()?;
        cmd.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        if let Some(ref dir) = ctx.working_dir {
            cmd.current_dir(dir);
        }

        let mut child = crate::platform::spawn_detached(&mut cmd)?;
        let pid = child.id();
        let shutdown_signal = ctx.graceful_shutdown_signal.clone();
        let process = crate::background::ToolHandoff::track_current_process(pid);
        crate::background::ToolHandoff::set_current_output_file(&info.output_file);

        loop {
            if let Some(status) = child.try_wait()? {
                drop(process);
                let output = tokio::fs::read_to_string(&info.output_file)
                    .await
                    .unwrap_or_default();
                let _ = tokio::fs::remove_file(&info.output_file).await;
                let _ = tokio::fs::remove_file(&info.status_file).await;
                return Ok(command_tool_output(output, status.code()).with_title(
                    params
                        .intent
                        .clone()
                        .unwrap_or_else(|| params.command.clone()),
                ));
            }

            // Once adopted, the background task owns this shell and reports
            // its exit; promoting it again would make one shell two tasks.
            if started.elapsed() >= timeout_duration
                && !crate::background::ToolHandoff::request_handoff()
                && crate::background::ToolHandoff::current_owner().is_none()
            {
                let elapsed = started.elapsed();
                manager
                    .register_detached_task(
                        &info,
                        "bash",
                        Some(display_name.clone()),
                        &ctx.session_id,
                        pid,
                        &started_at,
                        params.notify,
                        params.wake(),
                    )
                    .await;
                // Detached commands write straight to the output file, so no
                // in-process reader sees their output. Follow the file to keep
                // the task's progress bar live.
                spawn_detached_progress_follower(info.task_id.clone(), info.output_file.clone());

                let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
                let output = format!(
                    "Command exceeded the foreground timeout after {:.1}s and is continuing in background.\n\n\
                     Task ID: {}\n\
                     Name: {}\n\
                     Foreground time used: {:.1}s\n\
                     Output file: {}\n\
                     Status file: {}\n\n\
                     {}\n\
                     {BACKGROUND_WAIT_GUIDANCE}\n\n\
                     The command is still running; do not rerun it unless you intentionally want a second copy.",
                    timeout_ms as f64 / 1000.0,
                    info.task_id,
                    display_name,
                    elapsed.as_secs_f64(),
                    info.output_file.display(),
                    info.status_file.display(),
                    crate::tool::background_delivery_notice(params.wake()),
                );
                return Ok(ToolOutput::new(output)
                    .with_title(
                        params
                            .intent
                            .clone()
                            .unwrap_or_else(|| params.command.clone()),
                    )
                    .with_metadata(json!({
                        "background": true,
                        "task_id": info.task_id,
                        "output_file": info.output_file.to_string_lossy(),
                        "status_file": info.status_file.to_string_lossy(),
                        "timeout_promoted": true,
                        "foreground_timeout_ms": timeout_ms,
                        "foreground_elapsed_ms": elapsed_ms,
                        "pid": pid,
                    })));
            }

            if shutdown_signal
                .as_ref()
                .map(|signal| signal.is_set())
                .unwrap_or(false)
            {
                // The registered task owns the child across the reload.
                drop(process);
                manager
                    .register_detached_task(
                        &info,
                        "bash",
                        Some(display_name.clone()),
                        &ctx.session_id,
                        pid,
                        &started_at,
                        params.notify,
                        params.wake(),
                    )
                    .await;
                spawn_detached_progress_follower(info.task_id.clone(), info.output_file.clone());
                let output = format!(
                    "Command continued in background due to reload.\n\nTask ID: {}\nOutput file: {}\nStatus file: {}\n\n{}\n{BACKGROUND_WAIT_GUIDANCE}",
                    info.task_id,
                    info.output_file.display(),
                    info.status_file.display(),
                    crate::tool::background_delivery_notice(params.wake()),
                );
                return Ok(ToolOutput::new(output)
                    .with_title(
                        params
                            .intent
                            .clone()
                            .unwrap_or_else(|| params.command.clone()),
                    )
                    .with_metadata(json!({
                        "background": true,
                        "task_id": info.task_id,
                        "output_file": info.output_file.to_string_lossy(),
                        "status_file": info.status_file.to_string_lossy(),
                        "reload_persisted": true,
                        "pid": pid,
                    })));
            }

            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
