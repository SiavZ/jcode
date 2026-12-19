// Purpose: Implement the bash Tool contract, gating destructive commands and sandboxing before dispatching to foreground or background execution.
// Invariants: Destructive-command refusal and sandbox preparation run before any spawn, and background tasks stream both pipes concurrently and fail with exit code 124 on an explicit timeout.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash_destructive_gate.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_file_edit_hint.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/sandbox.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

#[async_trait]
impl Tool for BashTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        if cfg!(windows) {
            WINDOWS_SHELL_TOOL_DESCRIPTION
        } else {
            BASH_TOOL_DESCRIPTION
        }
    }

    fn parameters_schema(&self) -> Value {
        destructive_gate::bash_parameters_schema()
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let mut params: BashInput = serde_json::from_value(input)?;
        let run_in_background = params.run_in_background.unwrap_or(false);

        // Destructive-command gate (#604), before background dispatch.
        if let Some(refusal) = destructive_command_refusal(
            &params.command,
            params.justification.as_deref(),
            ctx.working_dir.clone(),
        ) {
            return Err(anyhow::anyhow!(refusal));
        }

        // Fails closed (sandbox_required_unavailable) before any spawn below.
        let sandbox = sandbox::prepare(
            &ctx.session_id,
            ctx.working_dir.as_deref(),
            tool_scratch_dir,
        )?;

        #[cfg(unix)]
        if let Some(wrapped) = wrap_repo_cargo_commands(&params.command, ctx.working_dir.as_deref())
        {
            params.command = wrapped;
        }

        if run_in_background {
            return self
                .execute_background(params, ctx, sandbox.clone())
                .await
                .map(|output| sandbox::annotate(output, sandbox.as_ref()));
        }

        // Auto-detect browser bridge commands and rewrite them to the installed
        // binary when available, but do not run setup automatically. Browser
        // setup should stay an explicit status/setup flow rather than a default
        // side effect of trying to use the browser.
        // The browser session helper spawns outside the sandbox; skip it when contained.
        if sandbox.is_none() && crate::browser::is_browser_command(&params.command) {
            params.command = crate::browser::rewrite_command_with_full_path(&params.command);

            // Give each agent its own browser session without blocking async workers.
            if !cfg!(windows)
                && jcode_env::var("BROWSER_SESSION").is_err()
                && let Some(session_name) =
                    crate::browser::ensure_browser_session_for_async(&ctx.session_id, None).await
            {
                params.command = format!("BROWSER_SESSION={} {}", session_name, params.command);
            }
        }

        // Foreground execution with stdin detection
        let hint = file_edit_hint(&params.command);
        let mut output = self
            .execute_foreground(&params, &ctx, sandbox.as_ref())
            .await?;
        if let Some(hint) = hint {
            output.output.push_str("\n\n");
            output.output.push_str(hint);
        }
        Ok(sandbox::annotate(output, sandbox.as_ref()))
    }
}

impl BashTool {
    /// Execute a command in the background
    async fn execute_background(
        &self,
        params: BashInput,
        ctx: ToolContext,
        sandbox: Option<SandboxPlan>,
    ) -> Result<ToolOutput> {
        let command = params.command.clone();
        let description = params.intent.clone();
        let display_name = summarize_background_command(description.as_deref(), &command);
        let working_dir = ctx.working_dir.clone();
        let cloud_environment = cloud_command_environment(working_dir.as_deref())?;
        let session_id_env = ctx.session_id.clone();
        // Capture before handing work to the manager. Its closure can start
        // after a caller has already replaced or cleared these overrides.
        let session_environment = crate::session_env::session_env(&ctx.session_id);
        let timeout_ms = background_timeout_ms(params.timeout);
        let timeout_duration = timeout_ms.map(Duration::from_millis);

        let wake = params.wake();
        let notify = params.notify || wake;
        let info = crate::background::global()
            .spawn_with_notify(
                "bash",
                Some(display_name.clone()),
                &ctx.session_id,
                notify,
                wake,
				move |output_path| async move {
                    #[cfg(all(test, not(windows)))]
                    tests::wait_for_session_env_launch_gate(&session_id_env).await;
					let mut cmd = build_contained_shell_command(&command, sandbox.as_ref());
					cmd.envs(cloud_environment);
					cmd.envs(session_environment);
                    crate::hooks::apply_current_client_terminal_env(cmd.as_std_mut());
					cmd.env("JCODE_SESSION_ID", &session_id_env);
					// build_shell_command runs the child in its own session
					// (setsid), so it is already its own process group leader.
                    cmd.kill_on_drop(true);
                    configure_background_command_stdio(&mut cmd);
                    if let Some(ref dir) = working_dir {
                        cmd.current_dir(dir);
                    }
                    let mut child = cmd
                        .spawn()
                        .map_err(|e| anyhow::anyhow!("Failed to spawn command: {}", e))?;
                    #[cfg(unix)]
                    let mut process_group_guard = ProcessGroupKillGuard::new(child.id());

                    // Stream output to file
                    let mut file = tokio::fs::File::create(&output_path)
                        .await
                        .map_err(|e| anyhow::anyhow!("Failed to create output file: {}", e))?;

                    // Read stdout and stderr truly concurrently using select!
                    // Sequential reads can deadlock if the unread pipe fills up.
                    let stdout = child.stdout.take();
                    let stderr = child.stderr.take();

                    let mut stdout_lines = stdout.map(|s| BufReader::new(s).lines());
                    let mut stderr_lines = stderr.map(|s| BufReader::new(s).lines());
                    let mut stdout_done = stdout_lines.is_none();
                    let mut stderr_done = stderr_lines.is_none();
                    let timeout = async {
                        match timeout_duration {
                            Some(duration) => tokio::time::sleep(duration).await,
                            None => std::future::pending().await,
                        }
                    };
                    tokio::pin!(timeout);
                    let status = loop {
                        tokio::select! {
                            _ = &mut timeout => {
                                #[cfg(unix)]
                                drop(process_group_guard);
                                let _ = child.start_kill();
                                let _ = child.wait().await;
                                let msg = timeout_message(timeout_ms.unwrap_or_default());
                                let timeout_line = format!("\n--- {} ---\n", msg);
                                file.write_all(timeout_line.as_bytes()).await.ok();
                                return Ok(TaskResult::failed(Some(124), msg));
                            }
                            status = child.wait(), if stdout_done && stderr_done => break status?,
                            line = async {
                                match stdout_lines.as_mut() {
                                    Some(r) => r.next_line().await,
                                    None => std::future::pending().await,
                                }
                            }, if !stdout_done => {
                                match line {
                                    Ok(Some(line)) => {
                                        handle_background_output_line(&output_path, &mut file, &line, false).await;
                                    }
                                    _ => { stdout_done = true; }
                                }
                            }
                            line = async {
                                match stderr_lines.as_mut() {
                                    Some(r) => r.next_line().await,
                                    None => std::future::pending().await,
                                }
                            }, if !stderr_done => {
                                match line {
                                    Ok(Some(line)) => {
                                        handle_background_output_line(&output_path, &mut file, &line, true).await;
                                    }
                                    _ => { stderr_done = true; }
                                }
                            }
                        }
                    };

                    #[cfg(unix)]
                    process_group_guard.disarm();
                    let exit_code = status.code();

                    // Write final status line
                    let status_line = format!(
                        "\n--- Command finished with exit code: {} ---\n",
                        exit_code.unwrap_or(-1)
                    );
                    file.write_all(status_line.as_bytes()).await.ok();

                    if status.success() {
                        Ok(TaskResult::completed(exit_code))
                    } else {
                        Ok(TaskResult::failed(
                            exit_code,
                            format!("Command exited with code {}", exit_code.unwrap_or(-1)),
                        ))
                    }
                },
            )
            .await;

        let notify_msg = crate::tool::background_delivery_notice(wake);

        let stall_msg = match params.stall_wake_seconds {
            Some(requested) => {
                match crate::background::global()
                    .arm_stall_watchdog(&info.task_id, requested)
                    .await
                {
                    Some(effective) => format!(
                        "Stall watchdog armed: you will be woken after {}s with no output or progress (resets on activity).\n",
                        effective
                    ),
                    None => String::new(),
                }
            }
            None => String::new(),
        };

        let output = format!(
            "Command started in background as requested.\n\n\
             Task ID: {}\n\
             Name: {}\n\
             Output file: {}\n\
             Status file: {}\n\n\
             {}\n{}\n\
             {BACKGROUND_WAIT_GUIDANCE}",
            info.task_id,
            display_name,
            info.output_file.display(),
            info.status_file.display(),
            notify_msg,
            stall_msg,
        );

        Ok(ToolOutput::new(output)
            .with_title(description.unwrap_or_else(|| format!("Background: {}", params.command)))
            .with_metadata(json!({
                "background": true,
                "task_id": info.task_id,
                "display_name": display_name,
                "output_file": info.output_file.to_string_lossy(),
                "status_file": info.status_file.to_string_lossy(),
            })))
    }
}
