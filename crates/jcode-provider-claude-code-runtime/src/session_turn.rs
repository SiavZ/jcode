// Purpose: Reconcile history and wakes, choose a child and drive the requested conversation turn.
// Invariants: Serialize prompt delivery and avoid replaying visible output after a child failure.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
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
use crate::exit::{Exit, FollowUp, Prompt, report_exit};
use crate::history::{NativeHistory, SeenHistory, after_earlier_prompts, newest_input_ran};
use crate::lifecycle::ChildRequest;
use crate::prompt::{
    self, CONTINUE_AFTER_EXIT, CONTINUE_IN_NEW_SESSION, CONTINUE_LOST_FOLLOW_UP,
    CONTINUE_SAVED_WORK, FOLLOW_UP_NOT_CONTINUED, LOST_FOLLOW_UP, NEW_SESSION_FOLLOW_UP,
};
use crate::self_turn::only_wakes;
use crate::settings::SessionStart;
use crate::turn::{self, TurnEnd, TurnRequest};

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
        let account = Self::usage_label(&instance);

        // A checkpoint vouches that jcode's history extends what the CLI
        // session saw. Without that, a lost follow-up may be of a branch the
        // user discarded (clear, undo, rewind) and nothing continues it. Nor
        // does anything go on by itself after a turn the user cancelled.
        let (mut continuous, mut cancelled) = (false, false);
        // What a child was sent is never new input again, also when its reply
        // differs from jcode's (text dropped on a stop or an error). With no
        // new input at all, only the last request's own input may be resent.
        // `unanswered`: where the context of a prompt begins that a child may have
        // run before it died. The CLI may not have stored it, so it is named.
        let mut state = self.state.lock().await;
        let retained = self.retained_messages(messages.len());
        let stopped = state.stopped_input(&messages);
        let boundary = retained.max(stopped.unwrap_or(0));
        let (missing_start, mut resend_start, mut unanswered) = {
            let seen = state.history.as_ref().map(|history| {
                (
                    history.missing_start(&messages),
                    history.cancelled,
                    history.input_start.min(messages.len()),
                    history.unanswered,
                )
            });
            match seen {
                Some((Ok(start), after_cancel, resend, unanswered)) => {
                    (continuous, cancelled) = (true, after_cancel);
                    (start, resend, unanswered)
                }
                Some((Err(reached), _, resend, unanswered)) => {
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
                        Some(start) => (start, resend, unanswered),
                        None => {
                            // The user left that branch, and its follow-ups.
                            let tokens = self.wake_tokens.lock();
                            tokens.unwrap_or_else(|p| p.into_inner()).take_unfinished();
                            state.history = None;
                            (after_earlier_prompts(&messages), 0, None)
                        }
                    }
                }
                // The first turn since a daemon restart (jcode names the
                // session it left): what ran before is not known here.
                None if stopped.is_some() || retained > 0 && resume_hint.is_none() => {
                    (boundary, boundary, None)
                }
                None if resume_hint.is_some() || state.hint_spent => {
                    (after_earlier_prompts(&messages), 0, None)
                }
                None => (0, 0, None),
            }
        };
        let missing_start = missing_start.max(boundary);
        resend_start = resend_start.max(boundary);
        let already_ran = newest_input_ran(&messages);
        let restored = {
            let tokens = self.wake_tokens.lock();
            tokens.unwrap_or_else(|p| p.into_inner()).take_restored()
        };
        let new = prompt::turn_input(&messages[missing_start..]);

        // That prompt is never input again: the child is asked to go on with it.
        let mut go_on = unanswered.is_some() && missing_start == messages.len();
        let adopts = !already_ran && new.images.is_empty() && only_wakes(&new.texts);
        // Claim and checkpoint before launch. A closed receiver at any point
        // before delivery leaves only context, never a request for the next turn.
        let mut prior = Vec::new();
        let mut unread = None;
        if !adopts && !already_ran && !go_on {
            state.admitted = Some(SeenHistory::new(&messages, NativeHistory::default()));
            let Some(indices) = self
                .claim_unread(&mut state, &messages, cancelled, &out)
                .await
            else {
                return;
            };
            prior = indices;
            unread = Some(missing_start + new.history_len);
        }
        let request = ChildRequest {
            tools: &tools,
            cwd,
            resume_hint: resume_hint.as_deref(),
            append_system_prompt: &append_system_prompt,
            adopts,
        };
        // Whether this request wrote any input to a child.
        let mut input_sent = false;
        // What a follow-up said, and its child's last words, when it died
        // having done nothing else. Only its own session can go on from there.
        let mut shown = NativeHistory::default();
        let mut died_talking: Option<String> = None;
        let mut published: Option<String> = None;
        // One automatic restart, when `Exit::recovers` allows it.
        for attempt in 0..2 {
            let previous = state.child.clone();
            let after_exit = previous.as_ref().is_some_and(|child| !child.is_alive());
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
                    return self
                        .launch_failed(&mut state, &messages, &prior, unread, err, &out)
                        .await;
                }
            };
            if !crate::lifecycle::publish_child(&child, &mut published, &out).await {
                return;
            }
            // Only unseen input is fresh. A replacement gets bounded context.
            let start = if already_ran || go_on {
                messages.len()
            } else if state.seeded || missing_start < messages.len() {
                missing_start
            } else {
                resend_start
            };
            let mut input = prompt::turn_input(&messages[start..]);
            let hinted = state.seeded && state.history.is_none();
            let from = if !state.seeded {
                0
            } else if hinted {
                // A persisted resume hint has no local checkpoint yet. Preserve
                // the native resume contract for that first request, but name
                // an unanswered prompt that is not sent again.
                prompt::turn_input(&messages).history_len.min(start)
            } else {
                unanswered.unwrap_or(missing_start).min(start)
            };
            let to = start + if hinted { 0 } else { input.history_len };
            let transcript = prompt::include_unread(&mut input, &messages, &prior, start, from..to);
            if go_on {
                input.texts = vec![CONTINUE_AFTER_EXIT.into()];
            } else if already_ran && (!state.seeded || transcript.is_some()) {
                input.texts = vec![CONTINUE_SAVED_WORK.into()];
            }
            let turn_uuid = uuid::Uuid::new_v4().to_string();
            // A lone wake adopts the CLI's own turn.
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
            let vouched = continuous || wakes.lost.iter().all(|wake| restored.contains(wake));
            let mut continue_lost: Option<&str> = None;
            if adopt
                && wakes.live.is_empty()
                && !wakes.lost.is_empty()
                && !cancelled
                && (resumed || vouched && died_talking.is_none())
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
            if let Some(tail) = &died_talking
                && continue_lost.is_none()
            {
                child.wake_tokens().leave_unfinished(wakes.lost);
                report_exit(&out, tail).await;
                return;
            }
            if let Some(text) = continue_lost {
                adopt = false;
                state.went_on |= after_exit;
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
            // Not one of jcode's own messages: those only ask to go on.
            let own_prompt = !adopt && continue_lost.is_none() && start < messages.len();
            state.went_on &= attempt > 0 || !own_prompt;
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
            let queued = child.wake_tokens().queued();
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
                steer_queue: steer_queue.clone().filter(|_| !state.outdated),
                on_rate_limits: &on_rate_limits,
                shown: shown.clone(),
            })
            .await;
            input_sent |= outcome.input_sent;

            // Keep admission separate from delivery. A user Stop consumes the
            // input, while an unsent wake can still collect the held turn.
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

            // jcode's request to go on with a follow-up is part of that one.
            let (sent, follow_up) = match continue_lost {
                Some(_) if outcome.acted => (Prompt::None, FollowUp::Acted),
                Some(_) => (Prompt::None, FollowUp::Talked),
                None => (outcome.prompt, outcome.follow_up),
            };
            let cannot_ask = child.cannot_ask.load(Ordering::SeqCst);
            let exit = Exit {
                prompt: sent,
                follow_up,
                shown: outcome.produced_output,
                acted: outcome.acted,
                nameable: prompt::can_be_named(&input),
                // Not on a branch the user may have left or after their Stop.
                continuous: adopt && continuous && !cancelled && outcome.session_id.is_none(),
                went_on: state.went_on,
                replaceable: attempt == 0 && !cannot_ask && !outcome.steered,
            };
            state.went_on &= !(adopt && ended);

            // A prompt that may have run is not sent again when its child died
            // in silence. The next one is only told about it.
            let exited = matches!(outcome.end, TurnEnd::Exited(_));
            let unsent = outcome.prompt == Prompt::Unsent;
            let silent = exited && !outcome.produced_output && !outcome.prompt_done;
            let may_have_run = (silent || outcome.prompt_cut) && (own_prompt || go_on) && !unsent;
            if may_have_run {
                unanswered = Some(from);
            } else if ended || !go_on && !unsent {
                unanswered = None;
            }

            let mut said = outcome.native_history.clone();
            let retry = unsent && exited && exit.recovers();
            unread = (unsent && exited && own_prompt && !already_ran && !outcome.steered)
                .then_some(start + input.history_len);
            let saved = !retry
                && unread.is_some_and(|start| {
                    self.preserve_unread(&mut state, &messages, &prior, start)
                });
            if !retry {
                state.seeded = true;
                let mut native = outcome.native_history;
                if let TurnEnd::Exited(tail) = &outcome.end {
                    // jcode drops the same output at this error as at the CLI's own.
                    native.observe(&StreamEvent::Error {
                        message: tail.clone(),
                        retry_after_secs: None,
                    });
                }
                let mut history = state
                    .admitted
                    .take()
                    .unwrap_or_else(|| SeenHistory::new(&messages, NativeHistory::default()));
                history.native = native;
                history.cancelled = outcome.end == TurnEnd::Cancelled;
                history.unanswered = unanswered;
                if start < messages.len() {
                    resend_start = start;
                }
                history.input_start = resend_start;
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
            let TurnEnd::Exited(tail) = outcome.end else {
                return;
            };
            let settled = exit.settle(&child, queued, &tail, &mut state.went_on, saved, &out);
            if !settled.await {
                return;
            }
            go_on |= may_have_run;
            // A closed stream is seen before anything is sent.
            turn::emit_all(&out, said.end_open_calls(), &mut said).await;
            shown = said;
            if sent == Prompt::None && exit.shown {
                died_talking = Some(tail);
            }
        }
    }
}
