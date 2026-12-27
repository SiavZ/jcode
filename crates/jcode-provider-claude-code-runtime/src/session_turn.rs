// Purpose: Reconcile history and wakes, choose a child and drive the requested conversation turn.
// Invariants: Serialize prompt delivery and avoid replaying visible output after a child failure.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// └── crates/jcode-provider-claude-code-runtime/src/provider.rs
//! Session turn orchestration, including retained-child history reconciliation.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::Result;
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use tokio::sync::mpsc;

use super::{ClaudeCodeProvider, ClaudeCodeRateLimits};
use crate::history::{NativeHistory, SeenHistory, after_earlier_prompts, newest_input_ran};
use crate::lifecycle::ChildRequest;
use crate::prompt;
use crate::settings::SessionStart;
use crate::turn::{self, TurnEnd, TurnRequest, exited_unexpectedly};

const LOST_FOLLOW_UP: &str = "Claude Code restarted before its own follow-up could be shown here. The follow-up stays in its session.";

/// Sent to a resumed session whose own follow-up was lost with its old child.
const CONTINUE_LOST_FOLLOW_UP: &str = "A background task you started has finished; its notification is above. Continue from where you left off.";

/// Shown when a new session's turn leaves the lost follow-up alone.
const FOLLOW_UP_NOT_CONTINUED: &str = "Claude Code started a new session before its own follow-up could be shown here. The follow-up was not continued.";

/// Shown when a new session is asked to go on in place of the lost follow-up.
const NEW_SESSION_FOLLOW_UP: &str = "Claude Code restarted in a new session before its own follow-up could be shown here. It was asked to check the current state and continue.";

/// Sent to a new session that replaced the one holding a follow-up. jcode
/// knows neither the event nor how far the old session got, so it claims neither.
const CONTINUE_IN_NEW_SESSION: &str = "This is an automatic message from jcode, not a new request from the user. \
The earlier Claude Code session of this conversation was replaced by this new one while it was about to continue on its own after a background event. \
jcode does not know what that event was or whether any task succeeded. \
Background tasks of the earlier session may have stopped with it or may still be running, and its last steps may be missing from the conversation above or only partly applied. \
First check the actual current state (files, git, running processes, task output) and do not repeat an action that already took effect. \
Then continue the unfinished work, or say briefly that nothing is left to do.";

/// Sent when the last request ran in part elsewhere and is run again: jcode
/// saved its tool rounds, but a transcript carries only text.
const CONTINUE_SAVED_WORK: &str = "This is an automatic message from jcode, not a new request from the user. \
The last request above was already being worked on before this session took over. \
Tool calls made for it are not shown above. \
First check the actual current state (files, git, running processes, task output) and do not repeat an action that already took effect. \
Then continue the unfinished work, or say briefly that nothing is left to do.";

impl ClaudeCodeProvider {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_turn(
        &self,
        messages: Vec<Message>,
        tools: Vec<ToolDefinition>,
        cwd: Option<PathBuf>,
        resume_hint: Option<String>,
        append_system_prompt: String,
        steer_queue: Option<jcode_agent_runtime::SoftInterruptQueue>,
        out: mpsc::Sender<Result<StreamEvent>>,
    ) {
        let _turn_guard = self.turn_lock.lock().await;
        let mut results = self.result_rx.lock().await;
        let instance = self.active_instance();
        let login_hint = self.login_hint(&instance);
        let usage_label = if instance.id == jcode_base::config::CLAUDE_CODE_DEFAULT_INSTANCE_ID {
            "Claude Code".to_string()
        } else {
            format!("Claude Code ({})", instance.display_label())
        };
        let account = usage_label.clone();

        // A checkpoint vouches that jcode's history extends what the CLI
        // session saw. Without that, a lost follow-up may be of a branch the
        // user discarded (clear, undo, rewind) and nothing continues it. Nor
        // does anything go on by itself after a turn the user cancelled.
        let (mut continuous, mut cancelled) = (false, false);
        // What a child was sent is never new input again, also when its reply
        // differs from jcode's (text dropped on a stop or an error). With no
        // new input at all, only the last request's own input may be resent.
        let (missing_start, resend_start) = {
            let mut state = self.state.lock().await;
            let seen = state.history.as_ref().map(|history| {
                (
                    history.missing_start(&messages),
                    history.cancelled,
                    history.input_start.min(messages.len()),
                )
            });
            match seen {
                Some((Ok(start), after_cancel, resend)) => {
                    (continuous, cancelled) = (true, after_cancel);
                    (start, resend)
                }
                Some((Err(reached), _, resend)) => {
                    // Resuming this CLI transcript would retain an edited or
                    // compacted-away branch. A fresh session gets current history.
                    jcode_base::logging::info(
                        "Claude Code: jcode's history differs from the CLI session, starting a new one",
                    );
                    if let Some(child) = state.child.take() {
                        self.retire_child(&child).await;
                    }
                    state.resume_id = None;
                    state.seeded = false;
                    state.hint_spent = true;
                    match reached {
                        // Kept: this turn may end with nothing sent.
                        Some(start) => (start, resend),
                        None => {
                            // The user left that branch, and its follow-ups.
                            let tokens = self.wake_tokens.lock();
                            tokens.unwrap_or_else(|p| p.into_inner()).take_unfinished();
                            state.history = None;
                            (0, 0)
                        }
                    }
                }
                // The first turn since a daemon restart (jcode names the
                // session it left): what ran before is not known here.
                None if resume_hint.is_some() && !state.hint_spent => {
                    (after_earlier_prompts(&messages), 0)
                }
                None => (0, 0),
            }
        };
        let already_ran = newest_input_ran(&messages);

        // The prompt that stands in for a lost follow-up; a retry resends it.
        let mut continue_lost: Option<&str> = None;
        let request = ChildRequest {
            tools: &tools,
            cwd,
            resume_hint: resume_hint.as_deref(),
            append_system_prompt: &append_system_prompt,
        };
        // Whether this request wrote any input to a child.
        let mut input_sent = false;
        // What a follow-up said, and its child's last words, when it died
        // having done nothing else. Only its own session can go on from there.
        let mut said: Option<(NativeHistory, String)> = None;
        // One automatic restart when the child died before producing output,
        // or in a follow-up that had only talked.
        for attempt in 0..2 {
            let mut state = self.state.lock().await;
            let previous = state.child.clone();
            let child = match self
                .launch_child(&mut state, &request, input_sent, &out)
                .await
            {
                Ok(Some(child)) => child,
                Ok(None) => {
                    if attempt > 0 {
                        self.end_follow_ups(&mut state);
                    }
                    return;
                }
                Err(err) => {
                    if out
                        .send(Ok(StreamEvent::Error {
                            message: format!("{err:#}"),
                            retry_after_secs: None,
                        }))
                        .await
                        .is_err()
                    {
                        jcode_base::logging::debug("Claude Code error receiver closed");
                    }
                    return;
                }
            };
            if attempt == 0 {
                if out
                    .send(Ok(StreamEvent::ConnectionType {
                        connection: "claude code cli (stream-json)".into(),
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
                if out
                    .send(Ok(StreamEvent::SessionId(
                        crate::lifecycle::stored_session_id(&child, child.session_id()),
                    )))
                    .await
                    .is_err()
                {
                    return;
                }
            }

            // Split only the unseen suffix. Consecutive user messages from a
            // previous request must not be resent as new input. A fresh child
            // gets the turns its predecessor saw as (bounded) transcript only:
            // joined to the new input, a prompt before it would run a second
            // time. A retry with no new input resends the last request, unless
            // jcode saved work on it: then nothing is input.
            let start = if already_ran {
                messages.len()
            } else if state.seeded || missing_start < messages.len() {
                missing_start
            } else {
                resend_start
            };
            let mut input = prompt::turn_input(&messages[start..]);
            let transcript = if state.seeded && state.history.is_none() {
                // A persisted resume hint has no local checkpoint yet. Preserve
                // the native resume contract for that first request, but name
                // an unanswered prompt that is not sent again.
                let asked = prompt::turn_input(&messages).history_len;
                prompt::transcript(&messages[asked.min(start)..start])
            } else {
                let seed_from = if state.seeded { missing_start } else { 0 };
                prompt::transcript(&messages[seed_from..start + input.history_len])
            };
            if already_ran && (!state.seeded || transcript.is_some()) {
                input.texts = vec![CONTINUE_SAVED_WORK.into()];
            }
            let turn_uuid = uuid::Uuid::new_v4().to_string();
            // A wake for a turn Claude Code started itself adopts that turn;
            // Claude Code already has the background event in its transcript.
            // Beside a real prompt, the prompt's turn shows the held output.
            let mut wakes = child.split_wakes(&mut input.texts);
            // With nothing new, this turn is the last request's again.
            let mut again = false;
            if start == messages.len() {
                let mut texts = prompt::turn_input(&messages[resend_start..]).texts;
                let seen = child.split_wakes(&mut texts);
                again = seen.only;
                wakes.lost.extend(seen.lost);
            }
            // What a turn left unfinished goes on in its own session, where
            // a replaced child must be asked to. A new session lacks it: it
            // is lost there.
            let replaced = previous.is_none_or(|old| !Arc::ptr_eq(&old, &child));
            if !state.seeded || replaced && (wakes.only || again) {
                wakes.lost.extend(child.wake_tokens().take_unfinished());
            }
            wakes.only |= again && !wakes.lost.is_empty();
            if attempt == 0 && (!continuous || cancelled) {
                // Lost wakes that come later are of that branch, or of the
                // work the user stopped, too. This turn's checkpoint will not
                // say so any more.
                child.wake_tokens().take_lost();
            }
            let resumed = matches!(child.launch.spec.session, SessionStart::Resume(_));
            let mut adopt = wakes.only && input.images.is_empty();
            // The child holding the follow-up was replaced before it was
            // shown. The resumed session has the notification but answers
            // nothing by itself, so ask it to continue. A new session, even
            // one that ran a prompt since, has only jcode's history, so it
            // is told to check before it acts.
            if continue_lost.is_none()
                && adopt
                && wakes.live.is_empty()
                && !wakes.lost.is_empty()
                && !cancelled
                && (resumed || continuous && said.is_none())
            {
                // One continuation answers every follow-up lost so far.
                wakes.lost.extend(child.wake_tokens().take_lost());
                continue_lost = Some(if resumed {
                    CONTINUE_LOST_FOLLOW_UP
                } else {
                    CONTINUE_IN_NEW_SESSION
                });
                if !resumed {
                    // A closed stream is seen before anything is sent.
                    let _ = out
                        .send(Ok(StreamEvent::StatusDetail {
                            detail: NEW_SESSION_FOLLOW_UP.into(),
                        }))
                        .await;
                }
            }
            if let Some((_, tail)) = &said
                && continue_lost.is_none()
            {
                child.wake_tokens().leave_unfinished(wakes.lost);
                let _ = out.send(Ok(exited_unexpectedly(tail))).await;
                return;
            }
            if let Some(text) = continue_lost {
                adopt = false;
                input.texts = vec![text.into()];
            } else if !wakes.lost.is_empty() {
                // A prompt or a live wake still runs. Alone, the follow-up
                // may be of a branch the user left (edited, rewound,
                // cancelled, or too long to check), so nothing continues it
                // and no inference runs. Say so rather than end as if there
                // was nothing; the wake is spent.
                let shown = out
                    .send(Ok(StreamEvent::StatusDetail {
                        detail: if resumed {
                            LOST_FOLLOW_UP
                        } else {
                            FOLLOW_UP_NOT_CONTINUED
                        }
                        .into(),
                    }))
                    .await;
                if adopt && wakes.live.is_empty() {
                    let _ = out
                        .send(Ok(StreamEvent::MessageEnd {
                            stop_reason: Some(jcode_message_types::NO_REPLY_STOP_REASON.into()),
                        }))
                        .await;
                    return;
                }
                if shown.is_err() {
                    return;
                }
                wakes.lost.clear();
            }
            // Unseen turns with no text (images, tool calls) count too. With
            // no checkpoint (a resume hint), the native session has them.
            let unseen = transcript.is_some()
                || state.history.is_some()
                    && messages[start..start + input.history_len].iter().any(|m| {
                        m.content
                            .iter()
                            .any(|b| !matches!(b, jcode_message_types::ContentBlock::Text { .. }))
                    });
            if adopt && (!state.seeded || unseen) {
                // The child lacks part of the conversation (a fresh session,
                // or turns another provider ran). Adopting would move the
                // checkpoint past it, so end quietly: the next prompt carries
                // that history and shows anything still held. The wake stays
                // unseen, so a later wake joined to it must still match.
                child.wake_tokens().restore(wakes);
                let _ = out
                    .send(Ok(StreamEvent::MessageEnd {
                        stop_reason: Some(jcode_message_types::NO_REPLY_STOP_REASON.into()),
                    }))
                    .await;
                return;
            }
            let user_line =
                (!adopt).then(|| prompt::user_line(&input, transcript.as_deref(), &turn_uuid));

            let binding = self.tool_approval_binding();
            let configured_mode = crate::settings::effective_permission_mode(
                &self.settings().permission_mode,
                &child.launch.spec.launch_args,
            );
            let approval = turn::TurnApproval::new(&child, binding, configured_mode);
            let rate_limits = self.rate_limits.clone();
            let usage_key = child.launch.instance.id.clone();
            let generation = child.usage_generation.load(Ordering::Acquire);
            let usage_label = account.clone();
            let on_rate_limits = move |limits: ClaudeCodeRateLimits| {
                if let Some(usage) = limits.account_usage(usage_label.clone()) {
                    jcode_provider_core::cli_usage::record_cli_account_usage(
                        &usage_key, generation, usage,
                    );
                }
                *rate_limits.lock().unwrap_or_else(|p| p.into_inner()) = Some(limits);
            };
            // This turn shows their follow-up, whose own end finishes them.
            child.wake_tokens().leave_unfinished(wakes.live.clone());
            let outcome = turn::drive_turn(TurnRequest {
                child: &child,
                user_line,
                turn_uuid,
                tools: &tools,
                approval,
                login_hint: login_hint.clone(),
                account: account.clone(),
                known_limits: self.rate_limit_snapshot(),
                out: &out,
                results: &mut results,
                steer_queue: steer_queue.clone(),
                on_rate_limits: &on_rate_limits,
                shown: said.as_ref().map(|(history, _)| history.clone()),
            })
            .await;
            input_sent |= outcome.input_sent;

            // Nothing reached the child, so the seen-history checkpoint must
            // stay put: the next request resends the full history.
            if outcome.end == TurnEnd::CancelledBeforeSend {
                // The continuation was not sent either; its wakes ask again,
                // unless their follow-up already ran when the user stopped it.
                if attempt > 0 {
                    self.end_follow_ups(&mut state);
                } else if adopt || continue_lost.is_some() {
                    child.wake_tokens().restore(wakes);
                }
                return;
            }

            // A Stop ends what earlier turns left unfinished, and so does the
            // child going on. A continuation that failed is still unfinished,
            // but not one that ended well before a steer failed.
            let ended = outcome.prompt_done
                || outcome.end == TurnEnd::Finished && !outcome.native_history.errored();
            if outcome.end == TurnEnd::Cancelled || ended && !adopt {
                child.wake_tokens().take_unfinished();
            } else if !ended {
                child.wake_tokens().leave_unfinished(wakes.lost);
            }

            // Its session has the notification and all it did, so it can go on.
            // Not on a branch the user may have left or after their Stop.
            let can_go_on =
                outcome.only_talked && continuous && !cancelled && outcome.session_id.is_none();
            let spoken = can_go_on.then(|| outcome.native_history.clone());

            // A prompt still queued when the child died never reached its
            // transcript; the next request carries it again.
            if !(outcome.prompt_unseen && matches!(outcome.end, TurnEnd::Exited(_))) {
                state.seeded = true;
                let mut history = SeenHistory::new(&messages, outcome.native_history);
                history.cancelled = outcome.end == TurnEnd::Cancelled;
                history.input_start = if start < messages.len() {
                    start
                } else {
                    resend_start
                };
                state.history = Some(history);
            }
            if let Some(session_id) = outcome.session_id {
                state.resume_id = Some(session_id);
            }
            if !outcome.child_usable
                && let Some(dead) = &state.child
            {
                // Output it still held dies with it; its wakes must say so.
                // It stays: the next launch reads whose session it was, which
                // another account cannot resume.
                self.retire_child(dead).await;
            }
            match outcome.end {
                TurnEnd::Finished
                | TurnEnd::Cancelled
                | TurnEnd::CancelledBeforeSend
                | TurnEnd::RateLimited => return,
                // The prompt may have run commands: it is never sent again.
                TurnEnd::Exited(_) if child.cannot_ask.load(Ordering::SeqCst) => {
                    let message = "Claude Code was stopped: an app that approves its tool calls attached, and it could not be told to ask for approval. Send a message to continue.";
                    let error = StreamEvent::Error {
                        message: message.into(),
                        retry_after_secs: None,
                    };
                    if out.send(Ok(error)).await.is_err() {
                        jcode_base::logging::debug("Claude Code error receiver closed");
                    }
                    return;
                }
                TurnEnd::Exited(tail) => {
                    if attempt == 0 && !outcome.produced_output && !outcome.prompt_done {
                        jcode_base::logging::warn(&format!(
                            "Claude Code exited mid-turn, restarting with --resume: {tail}"
                        ));
                        continue;
                    }
                    if attempt == 0
                        && let Some(history) = spoken
                    {
                        jcode_base::logging::warn(&format!(
                            "Claude Code exited while its own follow-up talked, going on with it: {tail}"
                        ));
                        said = Some((history, tail));
                        continue;
                    }
                    let _ = out.send(Ok(exited_unexpectedly(&tail))).await;
                    return;
                }
            }
        }
    }
}
