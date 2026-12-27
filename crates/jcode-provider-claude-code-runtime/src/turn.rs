// Purpose: Attach a turn, process streamed events and drain or interrupt a cancelled CLI request.
// Invariants: Correlate results to the current turn and prevent pending tool calls from outliving it.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn/approval.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn/protocol.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn/steer.rs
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

mod approval;
mod protocol;
mod steer;
pub use approval::TurnApproval;
use protocol::{
    HEARTBEAT_AFTER, LIMIT_RESULT_WAIT, PendingTools, answer_tool_call, await_result,
    handle_control, interrupt, names_turn, refuse_pending_tools, result_is_ours,
};
use steer::Steers;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use jcode_message_types::{StreamEvent, ToolDefinition};
use jcode_provider_core::NativeToolResult;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::history::NativeHistory;
use crate::process::{self, ChildEvent, ChildHandle};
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
    /// The prompt ended well by itself, whatever became of a steer that the CLI
    /// ran after it.
    pub prompt_done: bool,
    /// The user's words were written to the CLI: the prompt, or a steer.
    pub input_sent: bool,
    /// It adopted a follow-up that did nothing but talk, and nothing was
    /// written to the CLI beside it.
    pub only_talked: bool,
    /// It may have done more than talk, or a steer was written to the CLI.
    pub acted: bool,
    /// The CLI stopped reading in the middle of the prompt, or the user stopped
    /// the turn there. It is not known to have run, nor that it did not.
    pub prompt_cut: bool,
    /// Session id the CLI reported, when it differs from the child's.
    pub session_id: Option<String>,
    pub(crate) native_history: NativeHistory,
}

impl TurnOutcome {
    /// A turn that ended before the CLI answered anything.
    fn unanswered(end: TurnEnd, native_history: NativeHistory) -> Self {
        Self {
            end,
            produced_output: false,
            prompt_unseen: false,
            prompt_done: false,
            input_sent: false,
            only_talked: false,
            acted: false,
            child_usable: true,
            prompt_cut: false,
            session_id: None,
            native_history,
        }
    }
}

/// How long the CLI may take to read a prompt. One that stopped reading blocks
/// the write as soon as the pipe is full.
const PROMPT_WRITE_LIMIT: Duration = Duration::from_secs(60);

/// Inputs of one turn.
pub struct TurnRequest<'a> {
    pub child: &'a Arc<ChildHandle>,
    /// `None` adopts a turn Claude Code started on its own instead of prompting.
    pub user_line: Option<Value>,
    pub turn_uuid: String,
    pub tools: &'a [ToolDefinition],
    pub approval: TurnApproval,
    pub login_hint: String,
    /// Account name in usage-limit errors, e.g. `Claude Code (claude-hiq)`.
    pub account: String,
    /// Limits this child last reported: a repeated rejection names no reset.
    pub known_limits: Option<ClaudeCodeRateLimits>,
    pub out: &'a mpsc::Sender<Result<StreamEvent>>,
    pub results: &'a mut mpsc::Receiver<NativeToolResult>,
    /// Messages the user sends mid-turn; the CLI reads them at a tool boundary.
    pub steer_queue: Option<jcode_agent_runtime::SoftInterruptQueue>,
    pub on_rate_limits: &'a (dyn Fn(ClaudeCodeRateLimits) + Send + Sync),
    /// What this reply already shows from a child that died.
    pub(crate) shown: NativeHistory,
}

/// Drive one turn: write the user line, translate output, answer control
/// requests and bridge jcode tool calls until the turn's `result` arrives.
pub async fn drive_turn(req: TurnRequest<'_>) -> TurnOutcome {
    let TurnRequest {
        child,
        user_line,
        mut turn_uuid,
        tools,
        approval,
        login_hint,
        account,
        known_limits,
        out,
        results,
        steer_queue,
        on_rate_limits,
        shown,
    } = req;

    let (line_tx, mut line_rx) = mpsc::unbounded_channel();
    child.set_tools(tools);
    let self_started = child.attach_turn(line_tx);
    let adopt_only = user_line.is_none();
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
    // Text of such a turn, or of an earlier child, was shown last, so ours
    // starts a new paragraph.
    let mut after_foreign_text = shown.has_text();
    // The held follow-up reached its own end, unfailed.
    let mut follow_up_done = false;
    let mut queued = false;
    // Claude Code acknowledges each prompt (`command_lifecycle`) before its
    // output; once it has shown it does, lines before ours is acknowledged
    // belong to a turn it started on its own.
    let mut acknowledged = adopt_only || !child.acknowledges_prompts();
    let mut pending_tools: PendingTools = HashMap::new();
    let mut reported_session: Option<String> = None;
    let mut native_history = shown;
    let mut acted = false;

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
        return TurnOutcome::unanswered(end, native_history);
    }

    if let Some(user_line) = &user_line {
        let write = tokio::time::timeout(PROMPT_WRITE_LIMIT, child.send(user_line));
        let failed = tokio::select! {
            biased;
            written = write => match written {
                Ok(Ok(())) => None,
                Ok(Err(err)) => {
                    let tail = child.stderr_tail();
                    let tail = if tail.is_empty() { err.to_string() } else { tail };
                    Some((TurnEnd::Exited(tail), false))
                }
                Err(_) => Some((TurnEnd::Exited("it stopped reading its input".into()), true)),
            },
            _ = out.closed() => Some((TurnEnd::Cancelled, true)),
        };
        if let Some((end, prompt_cut)) = failed {
            if prompt_cut {
                // Half a line may be in the pipe, and the next one would join it.
                child.shutdown().await;
            }
            process::detach_turn(child, &mut line_rx).await;
            return TurnOutcome {
                prompt_unseen: !prompt_cut,
                prompt_cut,
                input_sent: true,
                child_usable: false,
                ..TurnOutcome::unanswered(end, native_history)
            };
        }
    }

    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_activity = Instant::now();
    let mut steer_poll = tokio::time::interval(steer::POLL);
    steer_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut steers = Steers::new(steer_queue);
    // The turn's end, held back while the CLI still has a steer to run.
    let mut held: Option<(Vec<StreamEvent>, Instant)> = None;
    let mut prompt_done = false;

    let mut end = loop {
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
                acted |= !crate::self_turn::only_talks(&line);
                // After a background task finishes, Claude Code runs its own
                // follow-up turn; our message stays "queued" until that ends.
                if line["type"] == "command_lifecycle" && line["command_uuid"] == turn_uuid.as_str() {
                    child.note_prompt_acknowledged();
                    acknowledged = true;
                    queued = line["state"] == "queued";
                    continue;
                }
                if line["type"] == "command_lifecycle"
                    && let Some(injected) = steers.observe(&line)
                {
                    // Started after the turn's end, the steer is the CLI's
                    // next command: its result now ends this turn.
                    if held.take().is_some()
                        && !adopt_only
                        && let Some(uuid) = line["command_uuid"].as_str()
                    {
                        turn_uuid = uuid.to_string();
                        translator.turn_uuid = Some(turn_uuid.clone());
                    }
                    if !emit_all(out, vec![injected], &mut native_history).await {
                        break TurnEnd::Cancelled;
                    }
                    continue;
                }
                // That turn's work is shown and its tool requests answered,
                // but its end is not ours unless this turn only adopts it. A
                // result that names our prompt is ours whatever its tag.
                let foreign = (queued || !acknowledged || (self_started_line && !adopt_only))
                    && !names_turn(&line, &turn_uuid);
                if self_started_line || foreign {
                    follow_up_done = crate::self_turn::follow_up_done(&line).unwrap_or(follow_up_done);
                }
                let owner = (!adopt_only).then_some(turn_uuid.as_str());
                if line["type"] == "result" && (foreign || !result_is_ours(child, &line, owner)) {
                    continue;
                }
                if line.get("type").and_then(Value::as_str) == Some("control_request") {
                    let events = handle_control(child, &line, tools, Some((&approval, out)), &mut pending_tools).await;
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
                    let stored = crate::lifecycle::stored_session_id(child, &session_id);
                    events.push(StreamEvent::SessionId(stored));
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
                let finished = outcome.turn_finished && !foreign;
                if finished && steers.pending() {
                    // The CLI runs the steer next by itself, so this stream
                    // stays open for it. An error here is not final either:
                    // the steer's own result reports one that persists.
                    let (end, shown): (Vec<_>, Vec<_>) = events.into_iter().partition(|event| {
                        matches!(event, StreamEvent::MessageEnd { .. } | StreamEvent::Error { .. })
                    });
                    events = shown;
                    jcode_base::logging::info(&format!(
                        "Claude Code: turn end held for an unstarted steer: {end:?}"
                    ));
                    held = Some((end, Instant::now()));
                    prompt_done |= crate::self_turn::follow_up_done(&line) == Some(true);
                }
                if !emit_all(out, events, &mut native_history).await {
                    break TurnEnd::Cancelled;
                }
                // A rejection of Claude Code's own turn; ours, still queued,
                // gets its own.
                if outcome.rate_limit_rejected && !foreign {
                    break TurnEnd::RateLimited;
                }
                if finished && held.is_none() {
                    break TurnEnd::Finished;
                }
            }
            Some(result) = results.recv() => {
                last_activity = Instant::now();
                answer_tool_call(child, &mut pending_tools, result).await;
            }
            _ = steer_poll.tick() => {
                // Only a CLI that reports `command_lifecycle` says when a steer
                // starts, and one sent before the prompt runs would join it.
                if acknowledged && !queued && child.acknowledges_prompts() {
                    steers.sync(child).await;
                }
                if held.as_ref().is_some_and(|(_, since)| {
                    !steers.pending() || since.elapsed() >= steer::START_WAIT
                }) {
                    break TurnEnd::Finished;
                }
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
    let only_talked = adopt_only && !steers.sent && !child.self_turns().acted;
    let mut child_usable = !matches!(end, TurnEnd::Exited(_));
    if !child_usable && held.is_some() {
        // The prompt had its result; only the steer's run died with the CLI.
        end = TurnEnd::Finished;
    }
    // A prompt still waiting behind Claude Code's own turn owns only a result
    // that names it; the unnamed one belongs to that turn.
    let owner = (!adopt_only).then_some(turn_uuid.as_str());
    let waiting = owner.is_some() && (queued || !acknowledged);
    // An interrupt leaves queued messages behind and the CLI then runs them, so
    // take unstarted steers back first. They are still in jcode's queue.
    let withdrawn = !child_usable || steers.withdraw_all(child).await;
    if end == TurnEnd::RateLimited {
        // Claude Code ends a rejected turn itself. An interrupt would put a
        // false "[Request interrupted by user]" in its transcript, which the
        // model reads on the next turn (e.g. a reload's continuation).
        child_usable =
            match await_result(child, &mut line_rx, owner, waiting, LIMIT_RESULT_WAIT).await {
                Some(usable) => usable,
                None => interrupt(child, &mut line_rx, &mut pending_tools, owner, waiting).await,
            };
    } else if end == TurnEnd::Cancelled && held.is_none() {
        child_usable = interrupt(child, &mut line_rx, &mut pending_tools, owner, waiting).await;
    }
    if child_usable && !withdrawn {
        jcode_base::logging::warn(
            "Claude Code: a steer could not be withdrawn; restarting the CLI",
        );
        child.shutdown().await;
        child_usable = false;
    }
    // Only now: at the end jcode delivers what is still in its queue, so the
    // CLI must not hold it too. A consumer that left changes nothing.
    if end == TurnEnd::Finished
        && let Some((events, _)) = held
    {
        emit_all(out, events, &mut native_history).await;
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
        prompt_done,
        input_sent: !adopt_only || steers.sent,
        only_talked,
        acted: acted || steers.sent,
        child_usable,
        prompt_cut: false,
        session_id: reported_session,
        native_history,
    }
}

pub(crate) async fn report_exit(out: &mpsc::Sender<Result<StreamEvent>>, tail: &str) {
    let detail = if tail.trim().is_empty() {
        String::new()
    } else {
        format!(": {}", tail.trim())
    };
    report(out, format!("Claude Code exited unexpectedly{detail}")).await;
}

pub(crate) async fn report(out: &mpsc::Sender<Result<StreamEvent>>, message: String) {
    let error = StreamEvent::Error {
        message,
        retry_after_secs: None,
    };
    if out.send(Ok(error)).await.is_err() {
        jcode_base::logging::debug("Claude Code error receiver closed");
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
