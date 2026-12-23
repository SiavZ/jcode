// Purpose: Persist workflow preferences and evaluate todo follow-ups, pause rearming and synchronous wait imbalance.
// Invariants: Validate session paths, serialize durable mutations and preserve explicit stop and retry budgets across reloads.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// └── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
//! Daemon-owned turn-end continuation for every client. The persisted session
//! policy owns auto-poke and workflow follow-ups, including while disconnected.
//! Clients only control and display this state.
use crate::{agent::Agent, protocol::ServerEvent, todo};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use tokio::sync::mpsc;

mod commands;
mod followups;
#[cfg(test)]
use commands::control;
#[cfg(test)]
use commands::launch_prompt;
pub(super) use commands::{control_for_turn, execute, handles};
#[cfg(test)]
use followups::reserve_policy_poke;
#[cfg(test)]
pub(super) use followups::run_followups;
pub(super) use followups::run_reserved_followups;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Workflow {
    kind: String,
    plan_only: bool,
    focus: Option<String>,
    active: bool,
}

const INTERRUPT_PAUSE_REARM_SECS: u64 = 5 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct LoopState {
    version: u32,
    poke_enabled: bool,
    rearm_on_user_turn: bool,
    user_prompt_since_pause: bool,
    paused_at_unix_secs: Option<u64>,
    paused_todo_fingerprint: Option<String>,
    workflow: Option<Workflow>,
    policy: todo::followup::FollowUpPolicy,
    turns: u64,
    last_notice: Option<String>,
    /// When the model was last flagged for sync wait. The model-facing window
    /// restarts here so each flag needs a fresh bad stretch. The TUI row does
    /// not reset.
    sync_wait_flagged_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl Default for LoopState {
    fn default() -> Self {
        Self {
            version: 1,
            poke_enabled: false,
            rearm_on_user_turn: false,
            user_prompt_since_pause: false,
            paused_at_unix_secs: None,
            paused_todo_fingerprint: None,
            workflow: None,
            policy: todo::followup::FollowUpPolicy::new(false),
            turns: 0,
            last_notice: None,
            sync_wait_flagged_at: None,
        }
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn todo_fingerprint(session_id: &str) -> Option<String> {
    let todos = match todo::load_todos(session_id) {
        Ok(todos) => todos,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load loop todo fingerprint for {session_id}: {error}"
            ));
            return None;
        }
    };
    match serde_json::to_string(&todos) {
        Ok(fingerprint) => Some(fingerprint),
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot serialize loop todo fingerprint for {session_id}: {error}"
            ));
            None
        }
    }
}

fn rearm_state(state: &mut LoopState) {
    state.rearm_on_user_turn = false;
    state.user_prompt_since_pause = false;
    state.paused_at_unix_secs = None;
    state.paused_todo_fingerprint = None;
    state.poke_enabled = true;
    state.policy = todo::followup::FollowUpPolicy::new(true);
    state.last_notice = None;
}

fn state_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn state_path_at(root: &Path, session_id: &str) -> Result<PathBuf> {
    if session_id.is_empty()
        || !session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        bail!("Invalid runtime session ID");
    }
    Ok(root.join("remote-loops").join(format!("{session_id}.json")))
}

fn state_path(session_id: &str) -> Result<PathBuf> {
    state_path_at(&crate::storage::jcode_dir()?, session_id)
}

fn read_state(path: &Path) -> Result<LoopState> {
    if !path.exists() {
        return Ok(LoopState::default());
    }
    let state: LoopState =
        crate::storage::read_json(path).context("Cannot read persisted remote loop state")?;
    if state.version != 1 {
        bail!("Unsupported remote loop state version {}", state.version);
    }
    Ok(state)
}

/// Initialize daemon continuation once for any session. Never re-arm an explicit
/// /poke off or reset completion gates when another client attaches.
pub(super) fn initialize_remote_session(session_id: &str, enabled: bool) -> Result<()> {
    let _lock = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    let path = state_path(session_id)?;
    if path.exists() {
        return Ok(());
    }
    let state = LoopState {
        poke_enabled: enabled,
        policy: todo::followup::FollowUpPolicy::new(enabled),
        ..Default::default()
    };
    crate::storage::write_json(&path, &state)?;
    Ok(())
}

/// Record that the user sent a prompt after an Escape interrupt paused
/// auto-poke, and re-arm if the pause timeout has also elapsed (or todos
/// changed). Never overrides an explicit `/poke off`.
pub(super) fn rearm_on_user_turn(session_id: &str) -> Result<bool> {
    let _lock = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    let path = state_path(session_id)?;
    if !path.exists() {
        return Ok(false);
    }
    let mut state = read_state(&path)?;
    if !state.rearm_on_user_turn {
        return Ok(false);
    }
    state.user_prompt_since_pause = true;
    let current_todo_fp = todo_fingerprint(session_id);
    let rearmed = maybe_rearm_paused_state(
        session_id,
        &mut state,
        now_unix_secs(),
        current_todo_fp.as_deref(),
    )
    .is_some();
    crate::storage::write_json(&path, &state)?;
    Ok(rearmed)
}

fn maybe_rearm_paused_state(
    session_id: &str,
    state: &mut LoopState,
    now_secs: u64,
    current_todo_fp: Option<&str>,
) -> Option<&'static str> {
    if !state.rearm_on_user_turn {
        return None;
    }
    let elapsed_ready = state
        .paused_at_unix_secs
        .is_some_and(|paused_at| now_secs.saturating_sub(paused_at) >= INTERRUPT_PAUSE_REARM_SECS);
    let todos_changed = state.paused_todo_fingerprint.as_deref() != current_todo_fp;
    let reason = if todos_changed {
        "todos_updated_after_interrupt"
    } else if elapsed_ready && state.user_prompt_since_pause {
        "pause_timeout_and_user_turn"
    } else {
        return None;
    };
    rearm_state(state);
    crate::logging::info(&format!(
        "AUTO_POKE_DECISION owner=daemon session={session_id} action=rearm reason={reason}"
    ));
    Some(reason)
}

fn update_state<T>(
    session_id: &str,
    action: impl FnOnce(&mut LoopState) -> Result<T>,
) -> Result<T> {
    let _lock = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    let path = state_path(session_id)?;
    let mut state = read_state(&path)?;
    let value = action(&mut state)?;
    crate::storage::write_json(&path, &state)?;
    Ok(value)
}

/// Only recent work counts, so an old slow stretch does not nag forever.
const SYNC_WAIT_WINDOW_SECS: i64 = 30 * 60;
/// Gaps longer than this between messages are idle time, not work.
const SYNC_WAIT_IDLE_GAP_MS: u64 = 10 * 60 * 1000;

/// Sync-wait sample over the recent window: tool time spent in waiting tools
/// against active wall time between messages.
pub(super) fn recent_sync_wait(
    messages: &[crate::session::StoredMessage],
    now: chrono::DateTime<chrono::Utc>,
    since: Option<chrono::DateTime<chrono::Utc>>,
) -> todo::sync_wait::SyncWaitSample {
    use crate::message::ContentBlock;
    let window_start = now - chrono::Duration::seconds(SYNC_WAIT_WINDOW_SECS);
    let cutoff = since.map_or(window_start, |since| since.max(window_start));
    let mut tool_names = std::collections::HashMap::new();
    let mut sample = todo::sync_wait::SyncWaitSample::default();
    let mut previous: Option<chrono::DateTime<chrono::Utc>> = None;
    for message in messages {
        for block in message.content.iter() {
            if let ContentBlock::ToolUse { id, name, .. } = block {
                tool_names.insert(id.clone(), name.clone());
            }
        }
        let Some(at) = message.timestamp else {
            continue;
        };
        if at < cutoff {
            previous = Some(at);
            continue;
        }
        if let Some(before) = previous {
            let gap = (at - before).num_milliseconds().max(0) as u64;
            let tool_ms = message.tool_duration_ms.unwrap_or(0);
            // A long foreground tool is work time even past the idle cap.
            sample.active_ms += gap.min(SYNC_WAIT_IDLE_GAP_MS.max(tool_ms));
        }
        previous = Some(at);
        let waited = message.content.iter().any(|block| {
            matches!(block, ContentBlock::ToolResult { tool_use_id, .. }
                if tool_names.get(tool_use_id).is_some_and(|name| todo::sync_wait::is_sync_wait_tool(name)))
        });
        if waited {
            sample.sync_ms += message.tool_duration_ms.unwrap_or(0);
        }
    }
    sample
}

/// Independent of todo follow-ups: when recent work is dominated by tool
/// waits, queue a visible system note for the model and restart the window.
fn maybe_flag_sync_wait(
    agent: &Agent,
    session_id: &str,
    snapshot: &todo::followup::TodoSnapshot,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let now = chrono::Utc::now();
    let imbalanced = todo::throughput::imbalance_nudge(&snapshot.todos).is_some();
    let flagged = update_state(session_id, |state| {
        let sample = recent_sync_wait(agent.messages(), now, state.sync_wait_flagged_at);
        let note = todo::sync_wait::sync_wait_nudge(&sample, imbalanced);
        if note.is_some() {
            state.sync_wait_flagged_at = Some(now);
        }
        Ok(note.map(|note| (note, sample)))
    })?;
    let Some((note, sample)) = flagged else {
        return Ok(());
    };
    let pct = sample.percent().unwrap_or(0);
    let _ = event_tx.send(ServerEvent::Notification {
        from_session: "runtime".into(),
        from_name: Some("sync wait".into()),
        notification_type: crate::protocol::NotificationType::Message {
            scope: Some("runtime".into()),
            channel: None,
            tldr: None,
        },
        message: format!(
            "⏳ Sync wait flag injected: {pct}% of recent working time spent waiting on tools."
        ),
    });
    agent.queue_soft_interrupt(
        note,
        Vec::new(),
        false,
        jcode_agent_runtime::SoftInterruptSource::System,
    );
    Ok(())
}

fn snapshot(session_id: &str) -> Result<todo::followup::TodoSnapshot> {
    Ok(todo::store::load_snapshot(
        &crate::storage::jcode_dir()?,
        session_id,
    ))
}

fn apply_effects(session_id: &str, effects: &todo::followup::TodoEffects) -> Result<()> {
    if effects.clear_gate_observations {
        todo::clear_gate_observations(session_id)?;
    }
    if effects.mark_long_session_review_delivered {
        todo::take_long_session_review_if_due(session_id)?;
    }
    Ok(())
}

fn continuation_suppression(state: &LoopState) -> Option<String> {
    if state.rearm_on_user_turn && !state.poke_enabled {
        Some("auto-poke is paused. Use /poke to resume now.".into())
    } else if let Some(workflow) = &state.workflow {
        if !workflow.active {
            Some(format!(
                "/{} is stopped. Use /{} resume to continue.",
                workflow.kind, workflow.kind
            ))
        } else if workflow.plan_only {
            Some(format!("/{} is in plan-only mode.", workflow.kind))
        } else {
            None
        }
    } else if !state.poke_enabled {
        Some("auto-poke is off. Use /poke on to enable it.".into())
    } else {
        None
    }
}

fn next_followup(
    state: &mut LoopState,
    snapshot: &todo::followup::TodoSnapshot,
) -> todo::followup::Decision {
    let decision = if let Some(reason) = continuation_suppression(state) {
        if !snapshot
            .todos
            .iter()
            .any(todo::followup::is_incomplete_todo)
        {
            return Default::default();
        }
        todo::followup::Decision {
            notice: Some(format!("Auto-poke skipped: {reason}")),
            ..Default::default()
        }
    } else {
        state.policy.decide_after_turn(snapshot, true)
    };
    state.turns += u64::from(decision.follow_up.is_some());
    state.last_notice = decision
        .follow_up
        .as_ref()
        .map(|f| f.notice.clone())
        .or_else(|| decision.notice.clone());
    decision
}

// Returning the error ends this dispatch. It is not a /poke off command:
// preserve both the user's preference and any concurrent pause or stop.
fn record_followup_error(state: &mut LoopState, error: &dyn std::fmt::Display) {
    if let Some(workflow) = state.workflow.as_mut() {
        if !workflow.active {
            return;
        }
        workflow.active = false;
        state.last_notice = Some(format!(
            "Paused after runtime error: {error}. Use /{} resume after recovery.",
            workflow.kind
        ));
    } else if state.poke_enabled {
        state.last_notice = Some(format!(
            "Follow-up failed: {error}. Auto-poke remains enabled for the next successful turn."
        ));
    }
}

#[cfg(test)]
#[path = "runtime_ssh_loops_tests.rs"]
mod tests;
