// Purpose: Own child I/O, control correlation, wake attachment, usage leases and process shutdown.
// Invariants: Keep request ids paired with replies and release process and quota ownership when the child retires.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/background.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/input.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/input.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
//! One persistent `claude` child per provider instance and the turn driver.
//!
//! The child speaks the Agent SDK stream-json protocol: host -> child lines on
//! stdin (`user`, `control_request`, `control_response`), child -> host lines
//! on stdout. A reader task owns stdout and routes every line to the active
//! turn's channel. Control requests that need no turn state are answered by
//! the reader itself so a child never stalls between turns.

mod input;
mod launch;
pub(crate) use input::{UNREAD, WRITE_LIMIT};
pub(crate) use launch::detach_turn;
pub use launch::spawn;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use jcode_message_types::{StreamEvent, ToolDefinition};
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

const LATE: &str = "Claude Code did not answer a control request in time";

/// The CLI did not answer a control request within its limit. For a launch that
/// is `initialize`, before which the CLI is sent no input.
#[derive(Debug)]
pub struct Unanswered(String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unanswered {}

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
    /// The latest turn's consumer, which leaves when the user presses Stop.
    turn_out: StdMutex<Option<mpsc::WeakSender<Result<StreamEvent>>>>,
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
    /// Permission mode it is in (changes with control `set_permission_mode`).
    pub(crate) permission_mode: StdMutex<String>,
    /// Waits for a client that starts to answer for the session.
    pub(crate) approver_wait: StdMutex<Option<tokio::task::AbortHandle>>,
    /// Stopped inside a turn, because it could not be made to ask.
    pub(crate) cannot_ask: std::sync::atomic::AtomicBool,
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
    pub(crate) retired: std::sync::atomic::AtomicBool,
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

    /// `initialize`, on a child that nothing else uses yet: its write counts into
    /// the limit too, as a CLI that reads nothing blocks a long one. A timeout
    /// can leave half a line on stdin, so the caller must kill the child.
    async fn initialize(&self, request: Value) -> Result<Value> {
        let answer = self.ask(request, INITIALIZE_TIMEOUT, Duration::MAX);
        match tokio::time::timeout(INITIALIZE_TIMEOUT, answer).await {
            Ok(answer) => answer,
            Err(_) => {
                lock(&self.pending).clear();
                Err(Unanswered(LATE.into()).into())
            }
        }
    }

    /// Send a host control request and wait for its response. `timeout` starts
    /// after the write: one cut short would break the lines that follow it.
    pub async fn control(&self, request: Value, timeout: Duration) -> Result<Value> {
        self.ask(request, timeout, WRITE_LIMIT).await
    }

    async fn ask(&self, request: Value, timeout: Duration, write: Duration) -> Result<Value> {
        let request_id = format!("jcode-{}", uuid::Uuid::new_v4());
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(request_id.clone(), tx);
        let line = control::control_request(&request_id, request);
        if let Err(err) = self.send_within(&line, write).await {
            lock(&self.pending).remove(&request_id);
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
                lock(&self.pending).remove(&request_id);
                Err(Unanswered(LATE.into()).into())
            }
        }
    }

    /// Route stdout lines to `tx` until the turn detaches. Lines of turns
    /// Claude Code started on its own are replayed first; returns whether there
    /// was such a turn to adopt.
    pub fn attach_turn(
        &self,
        tx: mpsc::UnboundedSender<ChildEvent>,
        out: &mpsc::Sender<Result<StreamEvent>>,
    ) -> bool {
        *lock(&self.turn_out) = Some(out.downgrade());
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

    /// The turns Claude Code started on its own.
    pub(crate) fn self_turns(&self) -> std::sync::MutexGuard<'_, SelfTurns> {
        lock(&self.self_turns)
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

    /// The wakes sent for this session's follow-ups.
    pub fn wake_tokens(&self) -> std::sync::MutexGuard<'_, WakeTokens> {
        lock(&self.launch.wake_tokens)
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
        lock(&self.stderr_tail).trim().to_string()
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
        // A writer stuck on a full pipe holds stdin until the child is gone.
        let stdin = tokio::time::timeout(Duration::from_millis(500), self.stdin.lock());
        if let Ok(mut stdin) = stdin.await {
            stdin.take();
        }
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
        kill_and_reap(child).await;
        guard.take();
    }

    /// Kill a child that never served a turn, with every process it started.
    async fn kill_group(&self) {
        let mut guard = self.child.lock().await;
        let Some(child) = guard.as_mut() else {
            return;
        };
        #[cfg(unix)]
        if let Some(pid) = child.id()
            // Not reaped yet, so the pid its group is named after is not reused.
            && let Err(error) =
                jcode_base::platform::signal_detached_process_group(pid, libc::SIGKILL)
        {
            jcode_base::logging::debug(&format!("Claude Code group kill failed: {error}"));
        }
        kill_and_reap(child).await;
        guard.take();
    }
}

async fn kill_and_reap(child: &mut Child) {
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
}

impl Drop for ChildHandle {
    fn drop(&mut self) {
        self.replace_approver_wait(None);
        self.release_usage();
    }
}

fn lock<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}
