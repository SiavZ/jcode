// Purpose: Bind provider configuration, child ownership, wake tokens and turn synchronization to a session.
// Invariants: Independent forks copy account and model selection while starting with no child or resume cursor.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/background.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/file_tool_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/file_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/follow_up.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/replay.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/rewind.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/history_continuity/mod.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/host_file_rewind.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/sidecar.rs
// └── src/cli/startup/provider_runtimes.rs
//! Claude Code provider runtime for jcode.
//!
//! Claude turns run through the user's installed `claude` CLI over the Agent
//! SDK stream-json protocol, the same way t3code drives Claude:
//!
//! - one long-lived `claude` child per jcode session (resumed with `--resume`),
//! - Claude Code owns the agent loop, built-in tools, compaction, auth and
//!   retries,
//! - jcode-only tools are served back to Claude over an in-process SDK MCP
//!   server (`mcp__jcode__<tool>`) and executed by jcode through the
//!   `NativeToolCall` / [`Provider::native_result_sender`] bridge,
//! - accounts are instances, each an isolated `CLAUDE_CONFIG_DIR`. jcode never
//!   reads or stores Claude Code credentials.

mod lifecycle;
mod probe;
mod provider;
pub use probe::{ClaudeCodeIdentity, probe_instance};

mod account_refresh;
mod background;
pub mod control;
mod exit;
mod file_tool_routing;
mod history;
pub mod process;
pub mod prompt;
mod self_turn;
mod session_turn;
pub mod settings;
mod tasks;
#[cfg(all(test, unix))]
mod tasks_process_tests;
pub mod translate;
pub mod turn;
pub mod usage;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use jcode_message_types::{Message, ToolDefinition};
use jcode_provider_core::{
    AccountPin, AccountPinSlot, AccountProviderKind, EventStream, ModelCatalogRefreshSummary,
    ModelRoute, NativeToolResult, NativeToolResultSender, Provider, SimpleCompletionError,
    SimpleCompletionUsage, summarize_model_catalog_refresh,
};
use serde_json::Value;
use tokio::sync::{Mutex, mpsc};
use tokio_stream::wrappers::ReceiverStream;

use crate::history::SeenHistory;
use crate::process::{ChildHandle, InitInfo, LaunchConfig};
use crate::settings::{ClaudeCodeInstance, ClaudeCodeSettings, SessionStart, SpawnSpec};
pub use crate::translate::{ClaudeCodeRateLimits, RateLimitWindow};

/// Provider name (`Provider::name`).
pub const PROVIDER_NAME: &str = "claude-code";
/// Per-session state: the live child and the Claude session it continues.
#[derive(Default)]
struct SessionState {
    child: Option<Arc<ChildHandle>>,
    /// Claude session id to resume when the next child starts.
    resume_id: Option<String>,
    /// Account and login of the last child, whose session `resume_id` is.
    resume_account: Option<(ClaudeCodeInstance, Option<String>)>,
    /// Whether the current Claude session already saw this conversation.
    seeded: bool,
    /// Fingerprints of the last request and the native output it produced.
    history: Option<SeenHistory>,
    /// Input admitted before launch, distinct from what a CLI has seen.
    /// On Stop this remains a boundary even if no stream event was published.
    admitted: Option<SeenHistory>,
    /// Unbound callers have no persistent session directory.
    unread: Option<history::Unread>,
    /// The agent's persisted resume id may only be used for the first child.
    /// Once a child ran (or the instance changed), it names a session this
    /// provider already moved past, possibly under another account.
    hint_spent: bool,
    /// A setting changed, and the child was kept only to show its follow-up. It
    /// gets no new input.
    outdated: bool,
    /// jcode went on by itself after a process died. Since then the user sent no
    /// prompt and no follow-up reached its own end.
    went_on: bool,
}

impl SessionState {
    fn stopped_input(&mut self, messages: &[jcode_message_types::Message]) -> Option<usize> {
        match self.admitted.take()?.missing_start(messages) {
            Ok(start) => Some(start),
            // A changed reply retains the admitted input. Only a changed
            // request invalidates the boundary itself.
            Err(reached) => reached,
        }
    }
}

/// Claude via the local Claude Code CLI.
pub struct ClaudeCodeProvider {
    settings: Arc<RwLock<ClaudeCodeSettings>>,
    /// Follow `[provider.claude_code]` in config.toml (accounts toggled in
    /// `/accounts` take effect without a restart). Off for explicit settings.
    live: bool,
    model: Arc<RwLock<String>>,
    effort: Arc<RwLock<Option<String>>>,
    pin: AccountPinSlot,
    state: Arc<Mutex<SessionState>>,
    control_child: Arc<StdMutex<Option<std::sync::Weak<ChildHandle>>>>,
    /// Turn lock: one in-flight turn per provider instance.
    turn_lock: Arc<Mutex<()>>,
    result_tx: mpsc::Sender<NativeToolResult>,
    result_rx: Arc<Mutex<mpsc::Receiver<NativeToolResult>>>,
    rate_limits: Arc<StdMutex<Option<ClaudeCodeRateLimits>>>,
    /// jcode session served, for background-task rows between turns.
    jcode_session: background::SessionSlot,
    /// Wakes sent and not yet adopted; they outlive the child that sent them.
    wake_tokens: Arc<StdMutex<self_turn::WakeTokens>>,
    host_tool_executor: Arc<AtomicBool>,
    /// Client MCP servers and tool env of the jcode session served.
    session_context: Arc<StdMutex<jcode_provider_core::SessionLaunchContext>>,
    /// Planning and client approval for native tools of the session served.
    tool_approval: Arc<StdMutex<jcode_provider_core::ToolApprovalBinding>>,
    /// The agent's queue of messages sent mid-turn, for the next request only.
    steer_queue: Arc<StdMutex<Option<jcode_agent_runtime::SoftInterruptQueue>>>,
}

impl Default for ClaudeCodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

fn read<T: Clone>(lock: &RwLock<T>) -> T {
    lock.read().unwrap_or_else(|p| p.into_inner()).clone()
}

fn write<T>(lock: &RwLock<T>, value: T) {
    *lock.write().unwrap_or_else(|p| p.into_inner()) = value;
}

/// Only a full-access host may retain a configured bypass while attached.
fn approval_permission_mode(
    binding: &jcode_provider_core::ToolApprovalBinding,
    configured: &'static str,
) -> &'static str {
    if binding.planning {
        "plan"
    } else if binding.approver.is_some()
        && !(binding.full_access && configured == "bypassPermissions")
    {
        "default"
    } else {
        configured
    }
}

impl ClaudeCodeProvider {
    fn usage_label(instance: &ClaudeCodeInstance) -> String {
        if instance.id == jcode_base::config::CLAUDE_CODE_DEFAULT_INSTANCE_ID {
            "Claude Code".to_string()
        } else {
            format!("Claude Code ({})", instance.display_label())
        }
    }

    fn take_admission(&self) -> Result<Option<jcode_provider_core::InputAdmission>> {
        let admission = self
            .session_context
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .admission
            .take();
        if let Some(input) = &admission {
            let session = self.jcode_session.lock().unwrap_or_else(|p| p.into_inner());
            anyhow::ensure!(
                session.as_deref() == Some(&input.session),
                "Claude input belongs to a different session"
            );
        }
        Ok(admission)
    }

    fn retained_messages(&self, len: usize) -> usize {
        self.session_context
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retained_messages
            .min(len)
    }

    async fn reset_cli(&self, replace_history: bool) -> Result<()> {
        let _turn_guard = self.turn_lock.lock().await;
        let mut state = self.state.lock().await;
        let child = state.child.take();
        state.resume_id = None;
        state.seeded = false;
        // Proof belongs to the transcript. Only a branch change discards
        // it. Claim and verify it under this same lock at the next launch.
        if replace_history {
            // Persisted sessions retire their own admissions atomically with
            // the rewind. A deferred reset may follow a newer admission.
            let session = self
                .jcode_session
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if !session
                .as_deref()
                .is_some_and(jcode_base::session::session_exists)
            {
                self.take_unread(&mut state)?;
            }
        }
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

    fn unread_path(&self) -> Result<Option<PathBuf>> {
        let session = self.jcode_session.lock().unwrap_or_else(|p| p.into_inner());
        let Some(id) = session.as_ref() else {
            return Ok(None);
        };
        jcode_base::session::Session::claude_unread_path(id).map(Some)
    }

    /// The turn lock serializes access. Claim the marker before delivery, so
    /// another daemon cannot deliver it again even if this one crashes.
    fn take_unread(&self, state: &mut SessionState) -> Result<Option<history::Unread>> {
        let Some(path) = self.unread_path()? else {
            return Ok(state.unread.take());
        };
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // A caller without a saved-session admission cannot claim or
        // discard a receipt belonging to the transcript owner.
        if serde_json::from_slice::<serde_json::Value>(&data).is_ok_and(|v| v["version"] == 2) {
            anyhow::bail!("Claude input belongs to a saved session. Reopen it before sending.");
        }
        std::fs::remove_file(path)?;
        Ok(Some(serde_json::from_slice(&data)?))
    }

    fn save_unread(&self, state: &mut SessionState, proof: history::Unread) -> Result<()> {
        if let Some(path) = self.unread_path()? {
            jcode_base::storage::write_json_secret(&path, &proof)?;
        } else {
            state.unread = Some(proof);
        }
        Ok(())
    }

    fn tool_approval_binding(&self) -> jcode_provider_core::ToolApprovalBinding {
        self.tool_approval
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Provider configured from `[provider.claude_code]`.
    pub fn new() -> Self {
        Self {
            live: true,
            ..Self::with_settings(jcode_base::auth::claude_code::settings())
        }
    }

    /// Provider with explicit settings (tests, embedding).
    pub fn with_settings(settings: ClaudeCodeSettings) -> Self {
        let default_model = jcode_base::config::config()
            .provider
            .default_model
            .clone()
            .map(|m| settings::normalize_model_id(&m))
            .filter(|m| m.starts_with("claude-"))
            .unwrap_or_else(|| jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string());
        let (result_tx, result_rx) = mpsc::channel(64);
        Self {
            settings: Arc::new(RwLock::new(settings)),
            live: false,
            model: Arc::new(RwLock::new(default_model)),
            effort: Arc::new(RwLock::new(None)),
            pin: AccountPinSlot::default(),
            state: Arc::new(Mutex::new(SessionState::default())),
            control_child: Default::default(),
            turn_lock: Arc::new(Mutex::new(())),
            result_tx,
            result_rx: Arc::new(Mutex::new(result_rx)),
            rate_limits: Arc::new(StdMutex::new(None)),
            jcode_session: Default::default(),
            wake_tokens: Default::default(),
            host_tool_executor: Arc::new(AtomicBool::new(false)),
            session_context: Default::default(),
            tool_approval: Default::default(),
            steer_queue: Default::default(),
        }
    }

    fn settings(&self) -> ClaudeCodeSettings {
        if self.live {
            return jcode_base::auth::claude_code::settings();
        }
        read(&self.settings)
    }

    fn binary(&self) -> String {
        self.settings().resolved_binary()
    }

    /// Configured instances (implicit `default` when none).
    pub fn instances(&self) -> Vec<ClaudeCodeInstance> {
        self.settings().effective_instances()
    }

    /// Instance this session uses: the pin, else the default instance.
    pub fn active_instance(&self) -> ClaudeCodeInstance {
        let settings = self.settings();
        self.pin
            .get()
            .and_then(|pin| settings.instance(&pin.label))
            .or_else(|| settings.instance(&settings.resolved_default_instance()))
            .unwrap_or_else(ClaudeCodeInstance::implicit_default)
    }

    /// Latest rate-limit snapshot reported by the CLI.
    pub fn rate_limit_snapshot(&self) -> Option<ClaudeCodeRateLimits> {
        self.rate_limits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn login_hint(&self, instance: &ClaudeCodeInstance) -> String {
        settings::login_command(&self.binary(), instance)
    }

    /// Independent provider for another session: same settings, model and
    /// pin, its own child and tool-result channel.
    fn fork_inner(&self) -> Self {
        let (result_tx, result_rx) = mpsc::channel(64);
        Self {
            settings: Arc::new(RwLock::new(self.settings())),
            live: self.live,
            model: Arc::new(RwLock::new(read(&self.model))),
            effort: Arc::new(RwLock::new(read(&self.effort))),
            pin: self.pin.fork(),
            state: Arc::new(Mutex::new(SessionState::default())),
            control_child: Default::default(),
            turn_lock: Arc::new(Mutex::new(())),
            result_tx,
            result_rx: Arc::new(Mutex::new(result_rx)),
            rate_limits: Arc::new(StdMutex::new(self.rate_limit_snapshot())),
            jcode_session: Default::default(),
            wake_tokens: Default::default(),
            host_tool_executor: Arc::new(AtomicBool::new(false)),
            session_context: Default::default(),
            tool_approval: Default::default(),
            steer_queue: Default::default(),
        }
    }
}
