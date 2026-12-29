// Purpose: Launch the account-bound CLI, initialize SDK control and route stdout to turns or idle handlers.
// Invariants: Validate the pinned token before spawn and refuse idle tool requests when no turn adopts them.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/background.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: claude [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
use super::*;

/// Spawn a child, start its reader tasks and run the `initialize` handshake.
pub async fn spawn(launch: LaunchConfig, tools: &[ToolDefinition]) -> Result<Arc<ChildHandle>> {
    let account_pin = launch
        .instance
        .jcode_account
        .as_deref()
        .map(jcode_base::auth::claude::pin_for_label)
        .transpose()?;
    if let Some(pin) = &account_pin {
        let (credentials, _) = jcode_base::auth::claude::load_credentials_scoped(
            jcode_base::auth::AccountScope::Pinned(pin),
        )?;
        anyhow::ensure!(
            launch.instance.env.get(settings::OAUTH_TOKEN_ENV) == Some(&credentials.access_token),
            "Saved Claude login changed before its child started"
        );
    }
    let argv = settings::build_instance_argv(&launch.spec, &launch.instance);
    let mut command = jcode_env::tokio_command(&launch.binary);
    command
        .args(&argv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Own group, so a reload stops the CLI's tool subprocesses with it.
    #[cfg(unix)]
    command.process_group(0);
    // The lane this session runs for (AM_ME, YARAN_*), as jcode's own Bash
    // tool gets it, rather than whatever pane started the shared server.
    jcode_base::hooks::apply_current_client_terminal_env(command.as_std_mut());
    let hosted_by_t3 = launch.spec.hosted_by_t3();
    command.envs(
        settings::TODO_TOOL_ENV
            .iter()
            .chain(hosted_by_t3.then_some(&settings::FOREGROUND_AGENT_ENV))
            .filter(|(key, _)| jcode_env::var_os(key).is_none())
            .copied(),
    );
    // Claude Code runs this session's tools, so it gets the session tool env,
    // minus anything that would change Claude Code's own login or home.
    // Instance env is applied after it and wins.
    command.envs(
        launch
            .spec
            .session_context
            .env
            .iter()
            .filter(|(key, _)| settings::is_session_env_passthrough(key)),
    );
    settings::apply_instance_env(&mut command, &launch.instance);
    if launch.instance.jcode_account.is_some() {
        // The CLI's host OAuth bridge excludes the sdk-ts entrypoint.
        command.env("CLAUDE_CODE_ENTRYPOINT", "local-agent");
        command.env("CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH", "1");
    }
    if let Some(cwd) = launch.cwd.as_ref().filter(|dir| dir.is_dir()) {
        command.current_dir(cwd);
    }
    jcode_base::logging::info(&format!(
        "Claude Code: spawning `{}` (instance {}, model {}, session {}, cwd {})",
        launch.binary,
        launch.instance.id,
        launch.spec.model,
        launch.spec.session.session_id(),
        launch
            .cwd
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<inherited>".into())
    ));
    let mut child = command.spawn().with_context(|| {
        format!(
            "Failed to start the Claude Code CLI `{}`. Install Claude Code or set [provider.claude_code].binary.",
            launch.binary
        )
    })?;
    let stdin = child.stdin.take().context("Claude Code stdin")?;
    let stdout = child.stdout.take().context("Claude Code stdout")?;
    let stderr = child.stderr.take().context("Claude Code stderr")?;

    let reload_stop = jcode_base::inherited_children::stop_before_reload(child.id());
    let stderr_tail = Arc::new(StdMutex::new(String::new()));
    let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let model = launch.spec.model.clone();
    let handle = Arc::new(ChildHandle {
        account_pin,
        account_token: Mutex::new(launch.instance.env.get(settings::OAUTH_TOKEN_ENV).cloned()),
        usage_generation: std::sync::atomic::AtomicU64::new(0),
        stdin: Mutex::new(Some(stdin)),
        child: Mutex::new(Some(child)),
        turn_tx: StdMutex::new(None),
        turn_out: StdMutex::new(None),
        pending: StdMutex::new(HashMap::new()),
        stderr_tail: stderr_tail.clone(),
        tasks: crate::tasks::NativeTasks::default(),
        background: crate::background::BackgroundTasks::new(launch.jcode_session.clone()),
        self_turns: StdMutex::new(SelfTurns::default()),
        labels_results: std::sync::atomic::AtomicBool::new(false),
        drained: std::sync::atomic::AtomicBool::new(false),
        acknowledges_prompts: std::sync::atomic::AtomicBool::new(false),
        retired: std::sync::atomic::AtomicBool::new(false),
        permission_mode: StdMutex::new(launch.spec.permission_mode.clone()),
        approver_wait: StdMutex::new(None),
        cannot_ask: Default::default(),
        launch,
        init: StdMutex::new(InitInfo::default()),
        exited: exited.clone(),
        tools: StdMutex::new(tools.to_vec()),
        model: StdMutex::new(model),
        _reload_stop: reload_stop,
    });

    // stderr: keep a short tail for error messages, log everything at debug.
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            jcode_base::logging::debug(&format!("Claude Code stderr: {line}"));
            let mut tail = stderr_tail.lock().unwrap_or_else(|p| p.into_inner());
            tail.push_str(&line);
            tail.push('\n');
            if tail.len() > 4000 {
                let cut = tail.len() - 4000;
                let cut = (cut..tail.len())
                    .find(|i| tail.is_char_boundary(*i))
                    .unwrap_or(tail.len());
                tail.drain(..cut);
            }
        }
    });

    // stdout: route lines.
    let weak = Arc::downgrade(&handle);
    tokio::spawn(async move {
        let mut clean = true;
        let mut lines = BufReader::new(stdout).lines();
        loop {
            let line = match lines.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) => break,
                Err(_) => {
                    clean = false;
                    break;
                }
            };
            let Some(handle) = weak.upgrade() else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                clean = false;
                jcode_base::logging::debug(&format!(
                    "Claude Code: non-JSON stdout line: {}",
                    trimmed.chars().take(200).collect::<String>()
                ));
                continue;
            };
            route_line(&handle, value).await;
        }
        if let Some(handle) = weak.upgrade() {
            handle.confirm_drain(clean).await;
            handle.release_usage();
            handle
                .exited
                .store(true, std::sync::atomic::Ordering::SeqCst);
            handle.tasks.exited();
            let tail = handle.stderr_tail();
            for (_, tx) in handle
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .drain()
            {
                if tx.send(Err(format!("Claude Code exited. {tail}"))).is_err() {
                    jcode_base::logging::debug("Claude Code reply receiver already closed");
                }
            }
            let tx = handle
                .turn_tx
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(tx) = tx
                && tx.send(ChildEvent::Exited(tail)).is_err()
            {
                jcode_base::logging::debug("Claude Code reply receiver already closed");
            }
        } else {
            exited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let mut init_request = control::initialize_request(
        handle.launch.spec.expose_mcp,
        &handle.launch.append_system_prompt,
    );
    if hosted_by_t3 {
        init_request["hooks"] = control::agent_hooks();
    }
    let started = std::time::Instant::now();
    let response = match handle.initialize(init_request).await {
        Ok(response) => response,
        Err(err) => {
            // The next launch may resume the same session: leave nothing of
            // this one running.
            handle.kill_group().await;
            let tail = handle.stderr_tail();
            return Err(if tail.is_empty() {
                err
            } else if err.is::<Unanswered>() {
                Unanswered(format!("{err}\n{tail}")).into()
            } else {
                anyhow!("{err}\n{tail}")
            });
        }
    };
    let info = InitInfo::from_response(&response);
    jcode_base::logging::info(&format!(
        "Claude Code: initialized in {}ms (account {}, plan {}, {} models)",
        started.elapsed().as_millis(),
        info.email.as_deref().unwrap_or("?"),
        info.subscription.as_deref().unwrap_or("?"),
        info.models.len()
    ));
    *handle.init.lock().unwrap_or_else(|p| p.into_inner()) = info;
    keep_subagent_default(&handle).await;
    Ok(handle)
}

/// An instance's own `--settings` replace jcode's, and with them the model of
/// subagents that name none. Add those keys to what the CLI holds in memory,
/// unless they set them. Nothing of theirs is written or put on a command line,
/// and a CLI that does not know the requests runs as it did.
async fn keep_subagent_default(handle: &ChildHandle) {
    if !settings::has_own_settings(&handle.launch.spec.launch_args) {
        return;
    }
    let limit = Duration::from_secs(15);
    let add = async {
        let held = json!({"subtype": "get_settings"});
        let held = handle.control(held, limit).await?;
        let sources = held["sources"].as_array().context("no settings sources")?;
        let mut env = settings::subagent_env(&handle.launch.instance);
        for source in sources.iter().filter(|s| s["source"] == "flagSettings") {
            env.retain(|key, _| source["settings"]["env"][*key].is_null());
        }
        if !env.is_empty() {
            let add = json!({"subtype": "apply_flag_settings", "settings": {"env": env}});
            handle.control(add, limit).await?;
        }
        anyhow::Ok(())
    };
    if let Err(error) = add.await {
        jcode_base::logging::warn(&format!(
            "Claude Code: its own --settings decide the subagent model: {error}"
        ));
    }
}

/// Route one stdout line: control responses resolve pending requests, hooks,
/// MCP handshake messages and idle control requests are answered here, everything
/// else goes to the turn.
async fn route_line(handle: &Arc<ChildHandle>, value: Value) {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "control_request" && value["request"]["subtype"] == "oauth_token_refresh" {
        let handle = handle.clone();
        // Refresh can need network I/O; keep routing stdout and tool replies.
        tokio::spawn(async move {
            crate::account_refresh::answer(&handle, &value).await;
        });
        return;
    }
    // Answered here, not by the turn: the CLI waits for every hook, and an
    // unadopted turn or an open approval would hold the answer back.
    if kind == "control_request" && value["request"]["subtype"] == "hook_callback" {
        let request_id = value["request_id"].as_str().unwrap_or("");
        let answer = control::hook_answer(&value["request"], |id| handle.tasks.is_running(id));
        if let Err(error) = handle
            .send(&control::control_success(request_id, answer))
            .await
        {
            jcode_base::logging::debug(&format!("Claude Code hook reply failed: {error}"));
        }
        return;
    }
    if kind == "control_request"
        && let Some(request) = value.get("request")
        && request.get("subtype").and_then(Value::as_str) == Some("mcp_message")
    {
        let message = request.get("message").cloned().unwrap_or(Value::Null);
        let tools = handle.tools();
        if let control::McpAction::Reply(reply) = control::handle_mcp_message_with_file_tools(
            &message,
            &tools,
            &handle.launch.spec.host_file_tools,
        ) {
            let request_id = value
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Err(error) = handle
                .send(&control::control_success(
                    request_id,
                    control::mcp_response_body(reply),
                ))
                .await
            {
                jcode_base::logging::debug(&format!("Claude Code MCP reply failed: {error}"));
            }
            return;
        }
    }
    match kind {
        "control_response" => {
            let response = value.get("response").cloned().unwrap_or(Value::Null);
            let request_id = response
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tx = handle
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&request_id);
            if let Some(tx) = tx {
                let outcome = if response.get("subtype").and_then(Value::as_str) == Some("error") {
                    Err(response
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                        .to_string())
                } else {
                    Ok(response.get("response").cloned().unwrap_or(Value::Null))
                };
                if tx.send(outcome).is_err() {
                    jcode_base::logging::debug("Claude Code reply receiver already closed");
                }
            }
        }
        "keep_alive" | "control_cancel_request" => {}
        _ => {
            // Background task events also arrive between turns, when no turn
            // would see them.
            if kind == "system" {
                handle.background.observe(&value);
            }
            handle.tasks.observe(&value);
            let (idle, armed) = handle.route(value);
            if let Some(generation) = armed {
                spawn_adopt_timeout(handle, generation);
            }
            if let Some(value) = idle {
                answer_idle(handle, &value).await;
            }
        }
    }
}

/// Stop routing to the turn that owns `rx`. Lines it left unread go back
/// through idle routing in order, so a self-started turn behind it is held
/// and woken rather than dropped.
pub(crate) async fn detach_turn(
    handle: &Arc<ChildHandle>,
    rx: &mut mpsc::UnboundedReceiver<ChildEvent>,
) {
    let mut idle = Vec::new();
    let mut armed = Vec::new();
    {
        let mut self_turns = lock(&handle.self_turns);
        *lock(&handle.turn_tx) = None;
        while let Ok(event) = rx.try_recv() {
            let (ChildEvent::Line(value) | ChildEvent::SelfStarted(value)) = event else {
                continue;
            };
            let (answer, generation) = self_turns.route_detached(value, || handle.wake_session());
            idle.extend(answer);
            armed.extend(generation);
        }
        if !handle.is_alive() {
            self_turns.died();
        }
        match self_turns.after_detach(|| handle.wake_session()) {
            Ok(generation) => armed.extend(generation),
            Err(refused) => idle.extend(refused),
        }
    }
    for generation in armed {
        spawn_adopt_timeout(handle, generation);
    }
    for value in idle {
        answer_idle(handle, &value).await;
    }
}

/// Refuse a self-started turn's tool requests if no jcode turn adopts it in
/// time, so the child does not wait forever.
fn spawn_adopt_timeout(handle: &Arc<ChildHandle>, generation: u64) {
    let handle = Arc::downgrade(handle);
    tokio::spawn(async move {
        tokio::time::sleep(crate::self_turn::ADOPT_WAIT).await;
        let Some(handle) = handle.upgrade() else {
            return;
        };
        let refused = lock(&handle.self_turns).abandon(generation);
        if !refused.is_empty() {
            jcode_base::logging::warn(
                "Claude Code: no jcode turn adopted its self-started turn; refusing its tool requests",
            );
        }
        for value in refused {
            answer_idle(&handle, &value).await;
        }
    });
}

/// Answer control requests that arrive while no turn is listening, so the
/// child never waits forever.
async fn answer_idle(handle: &Arc<ChildHandle>, value: &Value) {
    if value.get("type").and_then(Value::as_str) != Some("control_request") {
        return;
    }
    let request_id = value
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let request = value.get("request").cloned().unwrap_or(Value::Null);
    let subtype = request.get("subtype").and_then(Value::as_str).unwrap_or("");
    let reply = match subtype {
        "can_use_tool" => control::control_success(
            request_id,
            json!({"behavior": "deny", "message": "The jcode turn that requested this tool has ended."}),
        ),
        "mcp_message" => {
            let message = request.get("message").cloned().unwrap_or(Value::Null);
            // With the real tool list a known tool reads "turn ended", not "unknown tool".
            match control::handle_mcp_message_with_file_tools(
                &message,
                &handle.tools(),
                &handle.launch.spec.host_file_tools,
            ) {
                control::McpAction::Reply(reply) => {
                    control::control_success(request_id, control::mcp_response_body(reply))
                }
                control::McpAction::CallTool { jsonrpc_id, .. } => control::control_success(
                    request_id,
                    control::mcp_response_body(control::mcp_tool_result(
                        &jsonrpc_id,
                        &jcode_provider_core::NativeToolResult::error(
                            request_id.into(),
                            "The jcode turn that requested this tool has ended.".into(),
                        ),
                    )),
                ),
            }
        }
        other => match control::simple_control_answer(other) {
            Some(Ok(body)) => control::control_success(request_id, body),
            Some(Err(error)) => control::control_error(request_id, &error),
            None => return,
        },
    };
    if let Err(error) = handle.send(&reply).await {
        jcode_base::logging::debug(&format!("Claude Code idle reply failed: {error}"));
    }
}
