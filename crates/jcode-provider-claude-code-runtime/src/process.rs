//! One persistent `claude` child per provider instance and the turn driver.
//!
//! The child speaks the Agent SDK stream-json protocol: host -> child lines on
//! stdin (`user`, `control_request`, `control_response`), child -> host lines
//! on stdout. A reader task owns stdout and routes every line to the active
//! turn's channel. Control requests that need no turn state are answered by
//! the reader itself so a child never stalls between turns.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use jcode_message_types::ToolDefinition;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::control;
use crate::settings::{self, ClaudeCodeInstance, SpawnSpec};

/// How long the `initialize` control round trip may take.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);
/// Grace period after a control `interrupt` before the child is killed.
pub const INTERRUPT_GRACE: Duration = Duration::from_secs(3);
/// How long a held follow-up's control request waits for a turn to adopt it
/// before it is answered as if no turn were listening.
const ADOPT_TIMEOUT: Duration = Duration::from_secs(10);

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
}

/// A line routed to the active turn.
#[derive(Debug)]
pub enum ChildEvent {
    Line(Value),
    /// stdout closed (the child exited). Carries recent stderr.
    Exited(String),
}

/// Where stdout lines go.
#[derive(Default)]
struct Route {
    /// Sender for the active turn, if any.
    turn: Option<mpsc::UnboundedSender<ChildEvent>>,
    held: Held,
}

/// When a background task finishes, Claude Code runs its own follow-up turn.
/// Lines of that turn arriving while no turn is attached are kept here for
/// the turn that adopts them.
#[derive(Default)]
struct Held {
    lines: Vec<Value>,
    /// Claude Code turns among `lines`.
    turns: usize,
    /// The last of them has not sent its `result` yet.
    open: bool,
    /// Tasks Claude Code reported finished while idle, before a turn started.
    pending: HashSet<String>,
    /// Tasks the held turns follow up on.
    followed: HashSet<String>,
}

impl Held {
    /// Keep an idle line that belongs to a follow-up turn, else hand it back.
    fn keep(&mut self, value: Value) -> Option<Value> {
        let system = |subtype: &str| value["type"] == "system" && value["subtype"] == subtype;
        if system("task_notification")
            && let Some(id) = value["task_id"].as_str()
        {
            // A running follow-up turn gets it, else the next one does.
            let tasks = if self.open {
                &mut self.followed
            } else {
                &mut self.pending
            };
            tasks.insert(id.to_string());
        }
        if system("init") && !self.open && !self.pending.is_empty() {
            self.followed.extend(self.pending.drain());
            self.turns += 1;
            self.open = true;
        }
        if !self.open {
            return Some(value);
        }
        if value["type"] == "result" {
            self.open = false;
        }
        self.lines.push(value);
        None
    }
}

/// What a turn sees of the child's stdin plus its routing table.
pub struct ChildHandle {
    pub stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    route: StdMutex<Route>,
    /// Pending host -> child control requests awaiting a response.
    pending: StdMutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    stderr_tail: Arc<StdMutex<String>>,
    pub launch: LaunchConfig,
    pub init: StdMutex<InitInfo>,
    exited: Arc<std::sync::atomic::AtomicBool>,
    /// jcode tools offered over the SDK MCP server (latest turn's list).
    pub tools: StdMutex<Vec<ToolDefinition>>,
    /// Model the child currently runs (changes with control `set_model`).
    model: StdMutex<String>,
    /// Claude Code background tasks mirrored into jcode's task rows.
    background: crate::background::BackgroundTasks,
}

impl ChildHandle {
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

    /// Route stdout lines to `tx` until it is replaced or cleared. Held
    /// follow-up lines go first; returns how many Claude Code turns they hold.
    pub fn attach_turn(&self, tx: mpsc::UnboundedSender<ChildEvent>) -> usize {
        let mut route = self.route.lock().unwrap_or_else(|p| p.into_inner());
        // Tasks whose follow-up has not started yet stay for the next one.
        let pending = std::mem::take(&mut route.held.pending);
        let held = std::mem::replace(
            &mut route.held,
            Held {
                pending,
                ..Held::default()
            },
        );
        for line in held.lines {
            let _ = tx.send(ChildEvent::Line(line));
        }
        route.turn = Some(tx);
        held.turns
    }

    pub fn detach_turn(&self) {
        self.route.lock().unwrap_or_else(|p| p.into_inner()).turn = None;
    }

    /// Whether Claude Code reported every one of `tasks` finished while idle
    /// and runs its own follow-up turn for them. Waits briefly for that turn
    /// to start, as the completion is published just before it does.
    pub async fn follows_up(&self, tasks: &[String]) -> bool {
        for _ in 0..50 {
            {
                let held = &self.route.lock().unwrap_or_else(|p| p.into_inner()).held;
                if tasks.iter().all(|id| held.followed.contains(id)) {
                    return true;
                }
                if !tasks
                    .iter()
                    .all(|id| held.followed.contains(id) || held.pending.contains(id))
                {
                    return false;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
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
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        guard.take();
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
    let argv = settings::build_argv(&launch.spec);
    let mut command = Command::new(&launch.binary);
    command
        .args(&argv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // The lane this session runs for (AM_ME, YARAN_*), as jcode's own Bash
    // tool gets it, rather than whatever pane started the shared server.
    jcode_base::hooks::apply_current_client_terminal_env(command.as_std_mut());
    command.envs(
        settings::TODO_TOOL_ENV
            .iter()
            .filter(|(key, _)| std::env::var_os(key).is_none())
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

    let stderr_tail = Arc::new(StdMutex::new(String::new()));
    let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let model = launch.spec.model.clone();
    let handle = Arc::new(ChildHandle {
        stdin: Mutex::new(Some(stdin)),
        child: Mutex::new(Some(child)),
        route: StdMutex::default(),
        pending: StdMutex::new(HashMap::new()),
        stderr_tail: stderr_tail.clone(),
        background: crate::background::BackgroundTasks::new(launch.jcode_session.clone()),
        launch,
        init: StdMutex::new(InitInfo::default()),
        exited: exited.clone(),
        tools: StdMutex::new(tools.to_vec()),
        model: StdMutex::new(model),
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
            handle
                .exited
                .store(true, std::sync::atomic::Ordering::SeqCst);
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
                .route
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .turn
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
            let request_id = (kind == "control_request")
                .then(|| value["request_id"].as_str().unwrap_or("").to_string());
            // Checked and held under one lock, so `attach_turn` misses nothing.
            let unheld = {
                let mut route = handle.route.lock().unwrap_or_else(|p| p.into_inner());
                // Background task events also arrive between turns, when no
                // turn would see them. Idle: no turn, not even Claude Code's
                // own, will tell the model.
                if kind == "system" {
                    let idle = route.turn.is_none() && !route.held.open;
                    handle.background.observe(&value, idle);
                }
                let value = match &route.turn {
                    Some(tx) => match tx.send(ChildEvent::Line(value)) {
                        Ok(()) => return,
                        Err(mpsc::error::SendError(ChildEvent::Line(value))) => value,
                        Err(_) => return,
                    },
                    None => value,
                };
                route.held.keep(value)
            };
            match (unheld, request_id) {
                (Some(value), _) => answer_idle(handle, &value).await,
                (None, Some(request_id)) => answer_unadopted(handle, request_id),
                (None, None) => {}
            }
        }
    }
}

/// Answer a held control request the idle way if no turn adopts it in time,
/// so the child never waits forever.
fn answer_unadopted(handle: &Arc<ChildHandle>, request_id: String) {
    let weak = Arc::downgrade(handle);
    tokio::spawn(async move {
        tokio::time::sleep(ADOPT_TIMEOUT).await;
        let Some(handle) = weak.upgrade() else {
            return;
        };
        let line = {
            let mut route = handle.route.lock().unwrap_or_else(|p| p.into_inner());
            let lines = &mut route.held.lines;
            lines
                .iter()
                .position(|line| {
                    line["type"] == "control_request" && line["request_id"] == request_id.as_str()
                })
                .map(|index| lines.remove(index))
        };
        if let Some(line) = line {
            answer_idle(&handle, &line).await;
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
            match control::handle_mcp_message(&message, &[]) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_follow_up_turns_are_held_with_the_tasks_they_follow_up() {
        let system = |subtype: &str, task: &str| json!({"type": "system", "subtype": subtype, "task_id": task});
        let mut held = Held::default();
        // A turn no task notification started is not a follow-up.
        assert!(held.keep(system("init", "")).is_some());
        assert!(held.keep(system("task_notification", "a")).is_some());
        assert!(held.keep(system("init", "")).is_none());
        // Reported while the follow-up runs: that turn covers it too.
        assert!(held.keep(system("task_notification", "b")).is_none());
        assert!(held.keep(json!({"type": "result"})).is_none());
        assert!(held.keep(system("background_tasks_changed", "")).is_some());
        assert_eq!((held.turns, held.open, held.lines.len()), (1, false, 3));
        assert!(held.pending.is_empty());
        assert_eq!(held.followed, HashSet::from(["a".into(), "b".into()]));
    }
}
