// Purpose: Attach a turn, process streamed events and drain or interrupt a cancelled CLI request.
// Invariants: Correlate results to the current turn and prevent pending tool calls from outliving it.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// └── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
//! One user turn against a live `claude` child.

mod protocol;
use protocol::{
    HEARTBEAT_AFTER, LIMIT_RESULT_WAIT, PendingTools, answer_tool_call, handle_control, names_turn,
    refuse_pending_tools, result_is_ours,
};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use jcode_message_types::{StreamEvent, ToolDefinition};
use jcode_provider_core::NativeToolResult;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::control;
use crate::history::NativeHistory;
use crate::process::{self, ChildEvent, ChildHandle, INTERRUPT_GRACE};
use crate::translate::{ClaudeCodeRateLimits, Translator};

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEnd {
    /// The CLI sent the turn's `result`.
    Finished,
    /// The consumer dropped the stream (user cancelled).
    Cancelled,
    /// Cancelled before the prompt was sent: nothing reached the child, so the
    /// caller must not advance the seen-history checkpoint.
    CancelledBeforeSend,
    /// Claude Code rejected the turn for a usage limit.
    RateLimited,
    /// The child exited before the turn finished. Carries recent stderr.
    Exited(String),
}

/// Result of [`drive_turn`].
pub struct TurnOutcome {
    pub end: TurnEnd,
    /// Whether any assistant output reached the consumer.
    pub produced_output: bool,
    /// Whether the child is still usable for the next turn.
    pub child_usable: bool,
    /// The prompt never started: unsent, or still queued or unacknowledged
    /// when the turn ended.
    pub prompt_unseen: bool,
    /// Session id the CLI reported, when it differs from the child's.
    pub session_id: Option<String>,
    pub(crate) native_history: NativeHistory,
}

/// Inputs of one turn.
pub struct TurnRequest<'a> {
    pub child: &'a Arc<ChildHandle>,
    /// `None` adopts a turn Claude Code started on its own instead of prompting.
    pub user_line: Option<Value>,
    pub turn_uuid: String,
    pub tools: &'a [ToolDefinition],
    pub permission_mode: &'a str,
    /// Asks the attached client about native tools the CLI did not pre-approve.
    pub approver: Option<jcode_provider_core::ToolApprover>,
    /// The session's own mode, which decides when the client cannot answer.
    pub own_permission_mode: &'a str,
    pub login_hint: String,
    /// Account name in usage-limit errors, e.g. `Claude Code (claude-hiq)`.
    pub account: String,
    /// Limits this child last reported: a repeated rejection names no reset.
    pub known_limits: Option<ClaudeCodeRateLimits>,
    pub out: &'a mpsc::Sender<Result<StreamEvent>>,
    pub results: &'a mut mpsc::Receiver<NativeToolResult>,
    pub on_rate_limits: &'a (dyn Fn(ClaudeCodeRateLimits) + Send + Sync),
}

/// Drive one turn: write the user line, translate output, answer control
/// requests and bridge jcode tool calls until the turn's `result` arrives.
pub async fn drive_turn(req: TurnRequest<'_>) -> TurnOutcome {
    let TurnRequest {
        child,
        user_line,
        turn_uuid,
        tools,
        permission_mode,
        approver,
        own_permission_mode,
        login_hint,
        account,
        known_limits,
        out,
        results,
        on_rate_limits,
    } = req;

    let (line_tx, mut line_rx) = mpsc::unbounded_channel();
    child.set_tools(tools);
    let self_started = child.attach_turn(line_tx);
    let adopt_only = user_line.is_none();
    // The prompt whose result ends this turn; an adopting turn takes any.
    let owner = (!adopt_only).then_some(turn_uuid.as_str());
    // Drop results left over from an earlier, cancelled turn.
    while results.try_recv().is_ok() {}

    // An adopting turn ends at the self-started turn's `result`, whatever uuid it names.
    let mut translator =
        Translator::new(login_hint.clone(), (!adopt_only).then(|| turn_uuid.clone()))
            .for_account(account.clone())
            .with_known_limits(known_limits, child.model());
    // Shows Claude Code's own turns while we prompt; its error state (auth,
    // limits) must not leak into our turn's.
    let mut foreign_translator = Translator::new(login_hint, None).for_account(account);
    // Text of such a turn was shown last, so ours starts a new paragraph.
    let mut after_foreign_text = false;
    // The held follow-up reached its own end, unfailed.
    let mut follow_up_done = false;
    let mut queued = false;
    // Claude Code acknowledges each prompt (`command_lifecycle`) before its
    // output; once it has shown it does, lines before ours is acknowledged
    // belong to a turn it started on its own.
    let mut acknowledged = adopt_only || !child.acknowledges_prompts();
    let mut pending_tools: PendingTools = HashMap::new();
    let mut reported_session: Option<String> = None;
    let mut native_history = NativeHistory::default();

    // Nothing left to adopt (a prompt already showed it): end quietly, so the
    // wake counts as seen. A prompt cancelled while it waited is never sent.
    let nothing_to_adopt = adopt_only && !self_started;
    if nothing_to_adopt || out.is_closed() {
        let end = if nothing_to_adopt {
            let _ = out
                .send(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some(jcode_message_types::NO_REPLY_STOP_REASON.into()),
                }))
                .await;
            TurnEnd::Finished
        } else {
            TurnEnd::CancelledBeforeSend
        };
        process::detach_turn(child, &mut line_rx).await;
        return TurnOutcome {
            end,
            produced_output: false,
            prompt_unseen: false,
            child_usable: true,
            session_id: None,
            native_history,
        };
    }

    if let Some(user_line) = &user_line
        && let Err(err) = child.send(user_line).await
    {
        process::detach_turn(child, &mut line_rx).await;
        let tail = child.stderr_tail();
        return TurnOutcome {
            end: TurnEnd::Exited(if tail.is_empty() {
                err.to_string()
            } else {
                tail
            }),
            produced_output: false,
            prompt_unseen: true,
            child_usable: false,
            session_id: None,
            native_history,
        };
    }

    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_activity = Instant::now();

    let end = loop {
        tokio::select! {
            biased;
            _ = out.closed() => break TurnEnd::Cancelled,
            event = line_rx.recv() => {
                let (line, self_started_line) = match event {
                    Some(ChildEvent::Line(line)) => (line, false),
                    Some(ChildEvent::SelfStarted(line)) => (line, true),
                    Some(ChildEvent::Exited(tail)) => break TurnEnd::Exited(tail),
                    None => break TurnEnd::Exited(child.stderr_tail()),
                };
                last_activity = Instant::now();
                if self_started_line && line["type"] != "rate_limit_event" {
                    follow_up_done = line["type"] == "result" && line["subtype"] == "success" && line["is_error"] != true;
                }
                // After a background task finishes, Claude Code runs its own
                // follow-up turn; our message stays "queued" until that ends.
                if line["type"] == "command_lifecycle" && line["command_uuid"] == turn_uuid.as_str() {
                    child.note_prompt_acknowledged();
                    acknowledged = true;
                    queued = line["state"] == "queued";
                    continue;
                }
                // That turn's work is shown and its tool requests answered,
                // but its end is not ours unless this turn only adopts it. A
                // result that names our prompt is ours whatever its tag.
                let foreign = (queued || !acknowledged || (self_started_line && !adopt_only))
                    && !names_turn(&line, &turn_uuid);
                if line["type"] == "result" && (foreign || !result_is_ours(child, &line, owner)) {
                    continue;
                }
                if line.get("type").and_then(Value::as_str) == Some("control_request") {
                    let approval = approver
                        .as_ref()
                        .map(|approver| (approver, out, own_permission_mode));
                    let events = handle_control(child, &line, tools, permission_mode, approval, &mut pending_tools).await;
                    if !emit_all(out, events, &mut native_history).await {
                        break TurnEnd::Cancelled;
                    }
                    continue;
                }
                let outcome = if foreign {
                    foreign_translator.handle(&line)
                } else {
                    translator.handle(&line)
                };
                if let Some(limits) = outcome.rate_limits {
                    // Claude Code's own turn reports for the same child.
                    translator.note_limits(&limits);
                    on_rate_limits(limits);
                }
                let mut events = Vec::new();
                if let Some(session_id) = outcome.session_id
                    && session_id != child.session_id()
                    && reported_session.as_deref() != Some(session_id.as_str())
                {
                    reported_session = Some(session_id.clone());
                    events.push(StreamEvent::SessionId(session_id));
                }
                events.extend(outcome.events);
                // The server ends a request at an error, so one from Claude
                // Code's own turn must not reach ours.
                if foreign {
                    events.retain(|event| !matches!(event, StreamEvent::Error { .. }));
                }
                let has_text = events.iter().any(|e| matches!(e, StreamEvent::TextDelta(_)));
                if has_text && !foreign && after_foreign_text {
                    events.insert(0, StreamEvent::TextDelta("\n\n".into()));
                }
                if has_text {
                    after_foreign_text = foreign;
                }
                if !emit_all(out, events, &mut native_history).await {
                    break TurnEnd::Cancelled;
                }
                // A rejection of Claude Code's own turn; ours, still queued,
                // gets its own.
                if outcome.rate_limit_rejected && !foreign {
                    break TurnEnd::RateLimited;
                }
                if outcome.turn_finished && !foreign {
                    break TurnEnd::Finished;
                }
            }
            Some(result) = results.recv() => {
                last_activity = Instant::now();
                answer_tool_call(child, &mut pending_tools, result).await;
            }
            _ = heartbeat.tick() => {
                if last_activity.elapsed() >= HEARTBEAT_AFTER {
                    last_activity = Instant::now();
                    let _ = out
                        .send(Ok(StreamEvent::StatusDetail {
                            detail: "Claude Code is working".into(),
                        }))
                        .await;
                }
            }
        }
    };

    if follow_up_done {
        child.wake_tokens().take_unfinished();
    }
    let mut child_usable = !matches!(end, TurnEnd::Exited(_));
    // A prompt still waiting behind Claude Code's own turn owns only a result
    // that names it; the unnamed one belongs to that turn.
    let waiting = owner.is_some() && (queued || !acknowledged);
    if end == TurnEnd::RateLimited {
        // Claude Code ends a rejected turn itself. An interrupt would put a
        // false "[Request interrupted by user]" in its transcript, which the
        // model reads on the next turn (e.g. a reload's continuation).
        child_usable = match await_result(
            child,
            &mut line_rx,
            permission_mode,
            owner,
            waiting,
            LIMIT_RESULT_WAIT,
        )
        .await
        {
            Some(usable) => usable,
            None => {
                interrupt(
                    child,
                    &mut line_rx,
                    &mut pending_tools,
                    permission_mode,
                    owner,
                    waiting,
                )
                .await
            }
        };
    } else if end == TurnEnd::Cancelled {
        child_usable = interrupt(
            child,
            &mut line_rx,
            &mut pending_tools,
            permission_mode,
            owner,
            waiting,
        )
        .await;
    }
    // A background subagent's jcode tool call can still be open when the
    // turn ends. Late results are dropped by the next turn, so answer every
    // call now or Claude Code waits on it forever.
    while let Ok(result) = results.try_recv() {
        answer_tool_call(child, &mut pending_tools, result).await;
    }
    refuse_pending_tools(
        child,
        &mut pending_tools,
        "The jcode turn that requested this tool has ended.",
    )
    .await;
    process::detach_turn(child, &mut line_rx).await;
    TurnOutcome {
        end,
        // Shown output of Claude Code's own turn counts: a retry would store
        // a checkpoint without it.
        produced_output: translator.produced_output() || foreign_translator.produced_output(),
        prompt_unseen: waiting,
        child_usable,
        session_id: reported_session,
        native_history,
    }
}

async fn emit_all(
    out: &mpsc::Sender<Result<StreamEvent>>,
    events: Vec<StreamEvent>,
    native_history: &mut NativeHistory,
) -> bool {
    for event in events {
        native_history.observe(&event);
        if out.send(Ok(event)).await.is_err() {
            return false;
        }
    }
    true
}

/// Stop the running turn. Returns whether the child can be reused.
async fn interrupt(
    child: &Arc<ChildHandle>,
    line_rx: &mut mpsc::UnboundedReceiver<ChildEvent>,
    pending_tools: &mut PendingTools,
    permission_mode: &str,
    owner: Option<&str>,
    waiting: bool,
) -> bool {
    // Unblock tool calls jcode will no longer answer.
    refuse_pending_tools(child, pending_tools, "Cancelled by the user.").await;
    let request_id = format!("jcode-interrupt-{}", uuid::Uuid::new_v4());
    if child
        .send(&control::control_request(
            &request_id,
            json!({"subtype": "interrupt"}),
        ))
        .await
        .is_err()
    {
        child.shutdown().await;
        return false;
    }
    match await_result(
        child,
        line_rx,
        permission_mode,
        owner,
        waiting,
        INTERRUPT_GRACE,
    )
    .await
    {
        Some(usable) => usable,
        None => {
            jcode_base::logging::warn(
                "Claude Code: turn did not stop after interrupt; restarting the CLI",
            );
            child.shutdown().await;
            false
        }
    }
}

/// Wait up to `grace` for the `result` of `owner`'s turn (any turn's when
/// `None`), refusing new requests meanwhile. While `waiting` (the prompt is
/// queued or unacknowledged), only a result naming it counts. `Some(usable)`
/// when the turn ended or the child exited, `None` on timeout.
async fn await_result(
    child: &Arc<ChildHandle>,
    line_rx: &mut mpsc::UnboundedReceiver<ChildEvent>,
    permission_mode: &str,
    owner: Option<&str>,
    mut waiting: bool,
    grace: Duration,
) -> Option<bool> {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        match tokio::time::timeout_at(deadline, line_rx.recv()).await {
            // A held self-started turn's result is not a prompt's.
            Ok(Some(ChildEvent::SelfStarted(line)))
                if owner.is_some() && line["type"] == "result" => {}
            Ok(Some(ChildEvent::Line(line) | ChildEvent::SelfStarted(line))) => {
                match line.get("type").and_then(Value::as_str) {
                    Some("result")
                        if result_is_ours(child, &line, owner)
                            && (!waiting || owner.is_some_and(|uuid| names_turn(&line, uuid))) =>
                    {
                        return Some(true);
                    }
                    Some("command_lifecycle")
                        if owner.is_some_and(|uuid| line["command_uuid"] == uuid)
                            && (line["state"] == "started" || line["state"] == "queued") =>
                    {
                        child.note_prompt_acknowledged();
                        waiting = line["state"] == "queued";
                    }
                    // A prompt still queued behind Claude Code's own turn may
                    // be dropped with no result of its own.
                    Some("command_lifecycle")
                        if owner.is_some_and(|uuid| line["command_uuid"] == uuid)
                            && line["state"] == "cancelled" =>
                    {
                        return Some(true);
                    }
                    Some("control_request") => {
                        // Deny anything new while the turn winds down.
                        let mut ignored = HashMap::new();
                        let request = line.get("request").cloned().unwrap_or(Value::Null);
                        if request.get("subtype").and_then(Value::as_str) == Some("can_use_tool") {
                            let request_id =
                                line.get("request_id").and_then(Value::as_str).unwrap_or("");
                            let _ = child
                                .send(&control::control_success(
                                    request_id,
                                    json!({"behavior": "deny", "message": "Cancelled by the user."}),
                                ))
                                .await;
                        } else {
                            let _ = handle_control(
                                child,
                                &line,
                                &[],
                                permission_mode,
                                None,
                                &mut ignored,
                            )
                            .await;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Some(ChildEvent::Exited(_))) | Ok(None) => return Some(false),
            Err(_) => return None,
        }
    }
}
