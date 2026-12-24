// Purpose: Decide when live tool work can move to a background task and handle reload interruption.
// Invariants: Keep human prompts and waits in the foreground and require receipts from remote executors.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/continuation.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/sandbox.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/handoff_deadline_cleanup_tests.rs
// ├── crates/jcode-app-core/src/agent/handoff_live_output_tests.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/interruption.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc_tests.rs
use crate::agent::*;

pub(super) fn foreground_budget() -> Duration {
    Duration::from_millis(crate::config::config().tools.auto_background_timeout_ms)
}

pub(super) fn automatic_handoff_reason(budget: Duration) -> String {
    format!("automatically after {} seconds", budget.as_secs_f64())
}

/// A handle in the runtime is not a receipt from an SDK client or worker. Keep
/// the waiter alive until the owner confirms the result (or reports loss).
/// Explicit background bash is admitted by the task manager itself, and an
/// execution worker may still acknowledge its own user-requested handoff.
pub(super) fn requires_receipt(session: &str, name: &str) -> bool {
    let name = Registry::resolve_tool_name_for_session(session, name);
    matches!(name, "batch" | "codemode")
        || (name == "env" && crate::tool::remote_exec::sandbox::managed(session))
        || crate::tool::sdk::custom(session, name)
        || crate::tool::remote_exec::routes(name, session)
}

pub(super) fn auto_background_allowed(name: &str, input: &serde_json::Value) -> bool {
    // Human decisions belong to the live turn that owns the response channel.
    name != "ask_user" && !is_bg_wait(name, input)
}

pub(super) fn is_bg_wait(name: &str, input: &serde_json::Value) -> bool {
    name == "bg" && input.get("action").and_then(|value| value.as_str()) == Some("wait")
}

/// Name a handed-off task after the call's `intent`, so wait rows read
/// "Waiting for Run parser tests" instead of "Waiting for bash".
pub(super) fn handoff_display_name(input: &serde_json::Value) -> Option<String> {
    let intent = input.get("intent")?.as_str()?;
    let intent = intent.split_whitespace().collect::<Vec<_>>().join(" ");
    (!intent.is_empty()).then(|| crate::util::truncate_str(&intent, 28).to_string())
}

/// A handed-off bash or remote_exec call keeps the delivery it asked for:
/// `notify` defaults to true and `wake` to `notify`, as those tools define
/// them. Other tools' flags mean something else (communicate's `wake` wakes
/// its target), so they get the default delivery.
pub(super) fn handoff_delivery(
    session: &str,
    name: &str,
    input: &serde_json::Value,
) -> (bool, bool) {
    let resolved = Registry::resolve_tool_name_for_session(session, name);
    if crate::tool::sdk::custom(session, resolved) || !matches!(resolved, "bash" | "remote_exec") {
        return (true, true);
    }
    let flag = |key: &str| input.get(key).and_then(serde_json::Value::as_bool);
    let notify = flag("notify").unwrap_or(true);
    (notify, flag("wake").unwrap_or(notify))
}

pub(in crate::agent) fn has_user_prompt(queue: &SoftInterruptQueue) -> bool {
    queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|m| {
            matches!(
                m.source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            )
        })
}

/// ASAP is a user interleave (not necessarily `urgent`). Subscribe before
/// checking the queue so input during tool startup cannot miss the wakeup.
/// Recheck after waking in case the sender retracted the message.
pub(super) async fn user_prompt(session: &str, queue: &SoftInterruptQueue) {
    loop {
        let arrived = crate::wait_registry::user_input_arrived(session);
        if has_user_prompt(queue) {
            return;
        }
        arrived.await;
    }
}

pub(super) const PROMPT_REASON: &str = "to respond to a new user message";

/// Stop only the waiter, never the underlying task. This also covers a
/// prompt queued before bg wait could subscribe to the session signal.
pub(super) fn stop_wait(
    work: &tokio_util::task::AbortOnDropHandle<Result<crate::tool::ToolOutput>>,
) -> crate::tool::ToolOutput {
    work.abort();
    crate::tool::ToolOutput::new(
        "Wait ended for a new user message. Background tasks were not cancelled. Respond to the user first, then wait again if needed.",
    )
}

/// SDK callbacks and nonstreaming turns use the same policy as TUI turns.
pub(in crate::agent) async fn execute_with_background(
    registry: Registry,
    name: String,
    input: serde_json::Value,
    ctx: ToolContext,
    queue: SoftInterruptQueue,
) -> Result<crate::tool::ToolOutput> {
    execute_with_background_budget(registry, name, input, ctx, queue, foreground_budget()).await
}

async fn execute_with_background_budget(
    registry: Registry,
    name: String,
    input: serde_json::Value,
    ctx: ToolContext,
    queue: SoftInterruptQueue,
    budget: Duration,
) -> Result<crate::tool::ToolOutput> {
    let session_id = ctx.session_id.clone();
    let foreground = requires_receipt(&session_id, &name);
    let auto_background = !foreground && auto_background_allowed(&name, &input);
    let waiting = !foreground && is_bg_wait(&name, &input);
    let tool_name = name.clone();
    let display_name = handoff_display_name(&input);
    let (notify, wake) = handoff_delivery(&session_id, &name, &input);
    let handoff = Arc::new(crate::background::ToolHandoff::default());
    let requested = handoff.request_signal();
    let started = tokio::time::Instant::now();
    let work = crate::runtime_activity::spawn_session(
        &session_id,
        handoff.scope(crate::tool::inline_html::for_call(
            &session_id,
            &name,
            async move { registry.execute(&tool_name, input, ctx).await },
        )),
    )
    .ok_or_else(|| anyhow::anyhow!("Session transfer in progress; tool not accepted"))?;
    let mut work = tokio_util::task::AbortOnDropHandle::new(work);
    let reason = tokio::select! {
        biased;
        result = &mut work => return joined_tool(result),
        _ = user_prompt(&session_id, &queue), if auto_background || waiting => {
            if waiting {
                return Ok(stop_wait(&work));
            }
            PROMPT_REASON.to_string()
        }
        // The call's own handoff request (an explicit shell deadline) can come before the budget.
        // A caller-side handoff cannot acknowledge a pending external effect.
        _ = requested.notified(), if !foreground => automatic_handoff_reason(started.elapsed()),
        _ = handoff.budget_elapsed(budget), if auto_background && !budget.is_zero() => automatic_handoff_reason(budget),
    };
    // The task records the resolved name: its exit handling keys on `bash`.
    let resolved = Registry::resolve_tool_name_for_session(&session_id, &name);
    let info = crate::background::global()
        .adopt_handoff(
            Some(handoff),
            resolved,
            display_name,
            &session_id,
            notify,
            wake,
            work.detach(),
        )
        .await;
    Ok(crate::tool::ToolOutput::new(format!(
        "Tool '{}' was moved to background {} (task_id: {}).\n\n{}\n{}",
        name,
        reason,
        info.task_id,
        crate::tool::background_delivery_notice(wake),
        crate::tool::BACKGROUND_WAIT_GUIDANCE
    )))
}

/// A panic or abort is not proof that a tool failed before its side effect.
pub(super) fn joined_tool(
    result: std::result::Result<Result<crate::tool::ToolOutput>, tokio::task::JoinError>,
) -> Result<crate::tool::ToolOutput> {
    result.unwrap_or_else(|_| {
        Err(crate::tool::remote_exec::UnknownToolOutcome::new(
            "The tool task stopped before returning a result.",
        )
        .into())
    })
}

/// Returns true for an automatic handoff, false for a user/reload signal.
pub(super) async fn wait_for_tool_handoff(
    bg: &InterruptSignal,
    shutdown: &InterruptSignal,
    handoff: &crate::background::ToolHandoff,
    auto_background: bool,
    budget: Duration,
) -> bool {
    tokio::select! {
        biased;
        _ = shutdown.notified() => false,
        _ = bg.notified() => false,
        _ = handoff.budget_elapsed(budget), if auto_background && !budget.is_zero() => true,
    }
}

#[cfg(test)]
#[path = "turn_streaming_mpsc_handoff_tests.rs"]
mod handoff_tests;

pub(super) fn reload_interrupted_tool_result(tc: &ToolCall, elapsed_secs: f64) -> (String, bool) {
    if tc.name == "selfdev" {
        return ("Reload initiated. Process restarting...".to_string(), false);
    }

    let action = tc
        .input
        .get("action")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let is_wait_like =
        (tc.name == "bg" && action == "wait") || (tc.name == "swarm" && action == "await_members");

    if is_wait_like {
        let input = serde_json::to_string(&tc.input).unwrap_or_else(|_| "{}".to_string());
        let fate = if tc.name == "bg" {
            "Bash commands keep running across reloads, but other in-process tasks that did not finish within the reload grace period were stopped."
        } else {
            "The awaited agents may still be running."
        };
        return (
            format!(
                "[Tool '{}' wait interrupted by server reload after {:.1}s. {} Resume the wait with the same input to check the final status. Do not restart the underlying work. Input: {}]",
                tc.name, elapsed_secs, fate, input
            ),
            false,
        );
    }

    (
        format!(
            "[Tool '{}' interrupted by server reload after {:.1}s]",
            tc.name, elapsed_secs
        ),
        true,
    )
}

/// Called only after automatic continuations have been exhausted.
pub(super) fn incomplete_turn_stop(stop_reason: Option<&str>) -> Option<ServerEvent> {
    let reason = stop_reason?;
    if Agent::should_continue_after_stop_reason(reason)
        || Agent::is_stranded_tool_use_stop(Some(reason))
    {
        Some(ServerEvent::TurnStopped {
            reason: crate::protocol::TurnStopReason::LimitReached,
            message: format!(
                "The provider stopped with {reason} after automatic continuation attempts were exhausted. Output may be incomplete."
            ),
            provider_stop_reason: Some(reason.to_string()),
        })
    } else {
        None
    }
}
