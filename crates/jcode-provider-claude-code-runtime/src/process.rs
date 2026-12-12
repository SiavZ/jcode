//! One persistent `claude` child per provider instance and the turn driver.
//!
//! The child speaks the Agent SDK stream-json protocol: host -> child lines on
//! stdin (`user`, `control_request`, `control_response`), child -> host lines
//! on stdout. A reader task owns stdout and routes every line to the active
//! turn's channel. Control requests that need no turn state are answered by
//! the reader itself so a child never stalls between turns.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use jcode_message_types::ToolDefinition;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::control;
use crate::self_turn::{SelfTurns, WakeTokens, Wakes};
use crate::settings::{self, ClaudeCodeInstance, SpawnSpec};

/// How long the `initialize` control round trip may take.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);
/// Grace period after a control `interrupt` before the child is killed.
pub const INTERRUPT_GRACE: Duration = Duration::from_secs(3);

/// Data the CLI reports in its `initialize` response.
#[derive(Debug, Clone, Default)]
pub struct InitInfo {
    pub email: Option<String>,
    pub subscription: Option<String>,
    pub organization: Option<String>,
    /// `(alias value, resolved model id)` pairs, e.g. `("opus", "claude-opus-5-5")`.
    pub models: Vec<(String, String)>,
}

impl InitInfo {
    pub fn from_response(response: &Value) -> Self {
        let account = response.get("account");
        let field = |key: &str| {
            account
                .and_then(|a| a.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let models = response
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|m| {
                        let value = m.get("value").and_then(Value::as_str)?.to_string();
                        let resolved = m
                            .get("resolvedModel")
                            .and_then(Value::as_str)
                            .unwrap_or(&value)
                            .to_string();
                        Some((value, resolved))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            email: field("email"),
            subscription: field("subscriptionType"),
            organization: field("organization"),
            models,
        }
    }

    /// Concrete model ids the CLI offers (aliases resolved, deduplicated).
    pub fn model_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, resolved) in &self.models {
            let id = resolved.trim();
            if id.starts_with("claude-") && !out.iter().any(|m| m == id) {
                out.push(id.to_string());
            }
        }
        out
    }
}

/// Everything needed to (re)spawn a child.
#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub binary: String,
    pub instance: ClaudeCodeInstance,
    pub spec: SpawnSpec,
    pub cwd: Option<PathBuf>,
    pub append_system_prompt: String,
    /// jcode session served, shared with the provider.
    pub jcode_session: crate::background::SessionSlot,
    /// Tokens of wakes sent and not yet adopted, shared with the provider
    /// so a replacement child still knows a wake its predecessor sent.
    pub wake_tokens: Arc<StdMutex<WakeTokens>>,
}

/// A line routed to the active turn.
#[derive(Debug)]
pub enum ChildEvent {
    Line(Value),
    /// A line of a turn Claude Code started on its own (see `self_turn`).
    SelfStarted(Value),
    /// stdout closed (the child exited). Carries recent stderr.
    Exited(String),
}

/// What a turn sees of the child's stdin plus its routing table.
pub struct ChildHandle {
    pub stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    /// Sender for the active turn, if any.
    turn_tx: StdMutex<Option<mpsc::UnboundedSender<ChildEvent>>>,
    /// Pending host -> child control requests awaiting a response.
    pending: StdMutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    stderr_tail: Arc<StdMutex<String>>,
    pub launch: LaunchConfig,
    pub(crate) account_pin: Option<jcode_provider_core::AccountPin>,
    pub(crate) account_token: Mutex<Option<String>>,
    pub(crate) usage_generation: std::sync::atomic::AtomicU64,
    pub init: StdMutex<InitInfo>,
    exited: Arc<std::sync::atomic::AtomicBool>,
    /// jcode tools offered over the SDK MCP server (latest turn's list).
    pub tools: StdMutex<Vec<ToolDefinition>>,
    /// Model the child currently runs (changes with control `set_model`).
    model: StdMutex<String>,
    /// Claude Code background tasks mirrored into jcode's task rows.
    background: crate::background::BackgroundTasks,
    pub(crate) tasks: crate::tasks::NativeTasks,
    /// Lines of turns Claude Code started while no turn was attached.
    /// Lock order: this, then `turn_tx`.
    self_turns: StdMutex<SelfTurns>,
    /// The CLI names the prompt on its results, so one naming none is its own.
    labels_results: std::sync::atomic::AtomicBool,
    /// The CLI reports `command_lifecycle` for prompts.
    acknowledges_prompts: std::sync::atomic::AtomicBool,
    /// Being replaced: wakes it sends from now on cannot be shown. Set and
    /// read under the `wake_tokens` lock.
    retired: std::sync::atomic::AtomicBool,
    /// Stops this child before a daemon reload execs.
    _reload_stop: Option<jcode_base::inherited_children::ReloadStopGuard>,
}

impl ChildHandle {
    pub(crate) fn release_usage(&self) {
        jcode_provider_core::cli_usage::clear_cli_account_usage(
            &self.launch.instance.id,
            self.usage_generation
                .swap(0, std::sync::atomic::Ordering::AcqRel),
        );
    }

    pub fn is_alive(&self) -> bool {
        !self.exited.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn model(&self) -> String {
        self.model.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn set_model(&self, model: &str) {
        *self.model.lock().unwrap_or_else(|p| p.into_inner()) = model.to_string();
    }

    pub fn set_tools(&self, tools: &[ToolDefinition]) {
        *self.tools.lock().unwrap_or_else(|p| p.into_inner()) = tools.to_vec();
    }

    pub fn tools(&self) -> Vec<ToolDefinition> {
        self.tools.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn session_id(&self) -> &str {
        self.launch.spec.session.session_id()
    }

    /// Write one JSON line to the child's stdin.
    pub async fn send(&self, value: &Value) -> Result<()> {
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Claude Code stdin is closed"))?;
        let mut line = serde_json::to_string(value)?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .await
            .context("write to Claude Code stdin")?;
        stdin.flush().await.context("flush Claude Code stdin")?;
        Ok(())
    }

    /// Send a host control request and wait for its response.
    pub async fn control(&self, request: Value, timeout: Duration) -> Result<Value> {
        let request_id = format!("jcode-{}", uuid::Uuid::new_v4());
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(request_id.clone(), tx);
        if let Err(err) = self
            .send(&control::control_request(&request_id, request))
            .await
        {
            self.pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&request_id);
            return Err(err);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(response))) => Ok(response),
            Ok(Ok(Err(error))) => Err(anyhow!("Claude Code control request failed: {error}")),
            Ok(Err(_)) => Err(anyhow!(
                "Claude Code exited before answering a control request{}",
                self.stderr_suffix()
            )),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&request_id);
                Err(anyhow!(
                    "Claude Code did not answer a control request in time"
                ))
            }
        }
    }

    /// Route stdout lines to `tx` until the turn detaches. Lines of turns
    /// Claude Code started on its own are replayed first; returns whether there
    /// was such a turn to adopt.
    pub fn attach_turn(&self, tx: mpsc::UnboundedSender<ChildEvent>) -> bool {
        let mut self_turns = lock(&self.self_turns);
        let (held, present) = self_turns.take_for_attach();
        // This turn shows the held output, so wakes sent for it are stale.
        lock(&self.launch.wake_tokens).spend_all();
        for line in held {
            let _ = tx.send(ChildEvent::SelfStarted(line));
        }
        *lock(&self.turn_tx) = Some(tx.clone());
        // The stdout reader sets `exited` before it looks for a turn to tell,
        // so a child that died just before this attach is caught here.
        if self.exited.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = tx.send(ChildEvent::Exited(self.stderr_tail()));
        }
        present
    }

    /// Whether it holds a turn Claude Code started on its own, unshown.
    pub fn holds_self_turn(&self) -> bool {
        lock(&self.self_turns).holds()
    }

    /// Ask the jcode session for a turn that adopts a self-started one.
    fn wake_session(&self) -> bool {
        let Some(session_id) = lock(&self.launch.jcode_session).clone() else {
            return false;
        };
        let token = uuid::Uuid::new_v4().simple().to_string();
        {
            let mut tokens = lock(&self.launch.wake_tokens);
            let retired = self.retired.load(std::sync::atomic::Ordering::Relaxed);
            tokens.issue(token.clone(), retired);
        }
        jcode_base::bus::Bus::global().publish(jcode_base::bus::BusEvent::ProviderTurnStarted(
            jcode_base::bus::ProviderTurnStarted {
                session_id,
                message: crate::self_turn::wake_message(&token),
            },
        ));
        true
    }

    /// Take the wakes out of a turn's new input (see `self_turn::split_wakes`).
    pub fn split_wakes(&self, texts: &mut Vec<String>) -> Wakes {
        crate::self_turn::split_wakes(texts, &mut lock(&self.launch.wake_tokens))
    }

    /// Give back wakes whose turn never reached the child; it is retried.
    pub fn restore_wakes(&self, wakes: Wakes) {
        lock(&self.launch.wake_tokens).restore(wakes);
    }

    /// This child is being replaced. Output it holds, or still sends, for a
    /// wake goes with it, so those wakes report the loss instead of being
    /// spent by the replacement as if a turn had shown them.
    pub fn retire_wakes(&self) {
        let mut tokens = lock(&self.launch.wake_tokens);
        self.retired
            .store(true, std::sync::atomic::Ordering::Relaxed);
        tokens.lose_all();
    }

    pub(crate) fn labels_results(&self) -> bool {
        self.labels_results
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn acknowledges_prompts(&self) -> bool {
        self.acknowledges_prompts
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn note_prompt_acknowledged(&self) {
        self.acknowledges_prompts
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn note_labelled_result(&self) {
        self.labels_results
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Send a line to the attached turn, else hold or return it for an idle
    /// answer. Also returns a self-started turn's generation to time out.
    fn route(&self, value: Value) -> (Option<Value>, Option<u64>) {
        let mut self_turns = lock(&self.self_turns);
        let turn = lock(&self.turn_tx);
        if let Some(tx) = turn.as_ref() {
            if self_turns.drops(&value) {
                return (None, None);
            }
            let event = if self_turns.deliver_attached(&value) {
                ChildEvent::SelfStarted(value)
            } else {
                ChildEvent::Line(value)
            };
            match tx.send(event) {
                Ok(()) => return (None, None),
                Err(mpsc::error::SendError(ChildEvent::Line(value)))
                | Err(mpsc::error::SendError(ChildEvent::SelfStarted(value))) => {
                    return self_turns.route_detached(value, || self.wake_session());
                }
                Err(_) => return (None, None),
            }
        }
        drop(turn);
        self_turns.route_detached(value, || self.wake_session())
    }

    pub fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .trim()
            .to_string()
    }

    fn stderr_suffix(&self) -> String {
        let tail = self.stderr_tail();
        if tail.is_empty() {
            String::new()
        } else {
            format!(": {tail}")
        }
    }

    /// Stop the child: close stdin, SIGTERM, then SIGKILL.
    pub async fn shutdown(&self) {
        self.release_usage();
        self.exited.store(true, std::sync::atomic::Ordering::SeqCst);
        self.stdin.lock().await.take();
        let mut guard = self.child.lock().await;
        let Some(child) = guard.as_mut() else {
            return;
        };
        if tokio::time::timeout(Duration::from_millis(500), child.wait())
            .await
            .is_ok()
        {
            guard.take();
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            // SAFETY: plain signal to our own child pid.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
            if tokio::time::timeout(Duration::from_secs(2), child.wait())
                .await
                .is_ok()
            {
                guard.take();
                return;
            }
        }
        if let Err(error) = child.start_kill() {
            jcode_base::logging::debug(&format!("Claude Code child kill failed: {error}"));
        }
        match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                jcode_base::logging::warn(&format!("Claude Code child reap failed: {error}"))
            }
            Err(_) => jcode_base::logging::warn("Claude Code child did not exit after kill"),
        }
        guard.take();
    }
}

impl Drop for ChildHandle {
    fn drop(&mut self) {
        self.release_usage();
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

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
    let argv = settings::build_argv(&launch.spec);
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
    command.envs(
        settings::TODO_TOOL_ENV
            .iter()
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
        pending: StdMutex::new(HashMap::new()),
        stderr_tail: stderr_tail.clone(),
        tasks: crate::tasks::NativeTasks::default(),
        background: crate::background::BackgroundTasks::new(launch.jcode_session.clone()),
        self_turns: StdMutex::new(SelfTurns::default()),
        labels_results: std::sync::atomic::AtomicBool::new(false),
        acknowledges_prompts: std::sync::atomic::AtomicBool::new(false),
        retired: std::sync::atomic::AtomicBool::new(false),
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
        let mut lines = BufReader::new(stdout).lines();
        loop {
            let line = match lines.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) | Err(_) => break,
            };
            let Some(handle) = weak.upgrade() else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                jcode_base::logging::debug(&format!(
                    "Claude Code: non-JSON stdout line: {}",
                    trimmed.chars().take(200).collect::<String>()
                ));
                continue;
            };
            route_line(&handle, value).await;
        }
        if let Some(handle) = weak.upgrade() {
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
                let _ = tx.send(Err(format!("Claude Code exited. {tail}")));
            }
            let tx = handle
                .turn_tx
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(tx) = tx {
                let _ = tx.send(ChildEvent::Exited(tail));
            }
        } else {
            exited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let init_request = control::initialize_request(
        handle.launch.spec.expose_mcp,
        &handle.launch.append_system_prompt,
    );
    let started = now_millis();
    let response = handle
        .control(init_request, INITIALIZE_TIMEOUT)
        .await
        .map_err(|err| {
            let tail = handle.stderr_tail();
            if tail.is_empty() {
                err
            } else {
                anyhow!("{err}\n{tail}")
            }
        })?;
    let info = InitInfo::from_response(&response);
    jcode_base::logging::info(&format!(
        "Claude Code: initialized in {}ms (account {}, plan {}, {} models)",
        now_millis().saturating_sub(started),
        info.email.as_deref().unwrap_or("?"),
        info.subscription.as_deref().unwrap_or("?"),
        info.models.len()
    ));
    *handle.init.lock().unwrap_or_else(|p| p.into_inner()) = info;
    Ok(handle)
}

/// Route one stdout line: control responses resolve pending requests, MCP
/// handshake messages and idle control requests are answered here, everything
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
            let _ = handle
                .send(&control::control_success(
                    request_id,
                    control::mcp_response_body(reply),
                ))
                .await;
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
                let _ = tx.send(outcome);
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

fn lock<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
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
pub(crate) async fn answer_idle(handle: &Arc<ChildHandle>, value: &Value) {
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
    let _ = handle.send(&reply).await;
}
