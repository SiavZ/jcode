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

use anyhow::Result;
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use tokio::sync::mpsc;

use super::{ClaudeCodeProvider, ClaudeCodeRateLimits};
use crate::history::SeenHistory;
use crate::prompt;
use crate::turn::{self, TurnEnd, TurnRequest};

const LOST_FOLLOW_UP: &str = "Claude Code restarted before its own follow-up could be shown here. The follow-up stays in its session.";

/// Sent to a resumed session whose own follow-up was lost with its old child.
const CONTINUE_LOST_FOLLOW_UP: &str = "A background task you started has finished; its notification is above. Continue from where you left off.";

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

        let missing_start = {
            let mut state = self.state.lock().await;
            match state
                .history
                .as_ref()
                .map(|history| history.missing_start(&messages))
            {
                Some(Ok(start)) => start,
                Some(Err(())) => {
                    // Resuming this CLI transcript would retain an edited or
                    // compacted-away branch. A fresh session gets current history.
                    if let Some(child) = state.child.take() {
                        self.retire_child(&child).await;
                    }
                    state.resume_id = None;
                    state.seeded = false;
                    state.hint_spent = true;
                    state.history = None;
                    0
                }
                None => 0,
            }
        };

        // Set once a lost follow-up is resumed by prompt, so a retry resends it.
        let mut continue_lost = false;
        // One automatic restart when the child died before producing output.
        for attempt in 0..2 {
            let mut state = self.state.lock().await;
            let child = match self
                .ensure_child(
                    &mut state,
                    &tools,
                    cwd.clone(),
                    resume_hint.as_deref(),
                    &append_system_prompt,
                )
                .await
            {
                Ok(child) => child,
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
                    .send(Ok(StreamEvent::SessionId(child.session_id().to_string())))
                    .await
                    .is_err()
                {
                    return;
                }
            }

            // Split only the unseen suffix. Consecutive user messages from a
            // previous request must not be resent as new input. Fresh children
            // instead seed from the entire (bounded) conversation transcript.
            let start = if state.seeded { missing_start } else { 0 };
            let mut input = prompt::turn_input(&messages[start..]);
            let transcript = if state.seeded && state.history.is_none() {
                // A persisted resume hint has no local checkpoint yet. Preserve
                // the native resume contract for that first request.
                None
            } else {
                prompt::transcript(&messages[start..start + input.history_len])
            };
            let turn_uuid = uuid::Uuid::new_v4().to_string();
            // A wake for a turn Claude Code started itself adopts that turn;
            // Claude Code already has the background event in its transcript.
            // Beside a real prompt, the prompt's turn shows the held output.
            let wakes = child.split_wakes(&mut input.texts);
            let mut adopt = wakes.only && input.images.is_empty();
            // The child holding the follow-up was replaced before it was
            // shown. The resumed session has the notification but answers
            // nothing by itself, so ask it to continue.
            if continue_lost
                || adopt && wakes.live.is_empty() && !wakes.lost.is_empty() && state.seeded
            {
                continue_lost = true;
                adopt = false;
                input.texts = vec![CONTINUE_LOST_FOLLOW_UP.into()];
            }
            if !continue_lost && !wakes.lost.is_empty() && (!adopt || !wakes.live.is_empty()) {
                // A prompt or a live wake still runs; the resumed session has
                // the lost follow-up.
                if out
                    .send(Ok(StreamEvent::StatusDetail {
                        detail: LOST_FOLLOW_UP.into(),
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            if adopt && wakes.live.is_empty() && !wakes.lost.is_empty() {
                // A new session lacks the follow-up; its old transcript keeps
                // it. Say so rather than end as if there was nothing.
                let _ = out
                    .send(Ok(StreamEvent::Error {
                        message: LOST_FOLLOW_UP.into(),
                        retry_after_secs: None,
                    }))
                    .await;
                return;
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
                child.restore_wakes(wakes);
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
            let own_permission_mode = if binding.planning {
                "plan"
            } else {
                configured_mode
            };
            // The mode ensure_child matched; a reused child may have launched
            // with another one.
            let permission_mode = super::approval_permission_mode(&binding, configured_mode);
            let rate_limits = self.rate_limits.clone();
            let usage_key = child.launch.instance.id.clone();
            let generation = child
                .usage_generation
                .load(std::sync::atomic::Ordering::Acquire);
            let usage_label = account.clone();
            let on_rate_limits = move |limits: ClaudeCodeRateLimits| {
                if let Some(usage) = limits.account_usage(usage_label.clone()) {
                    jcode_provider_core::cli_usage::record_cli_account_usage(
                        &usage_key, generation, usage,
                    );
                }
                *rate_limits.lock().unwrap_or_else(|p| p.into_inner()) = Some(limits);
            };
            let outcome = turn::drive_turn(TurnRequest {
                child: &child,
                user_line,
                turn_uuid,
                tools: &tools,
                permission_mode,
                approver: binding.approver,
                own_permission_mode,
                login_hint: login_hint.clone(),
                account: account.clone(),
                out: &out,
                results: &mut results,
                steer_queue: steer_queue.clone(),
                on_rate_limits: &on_rate_limits,
            })
            .await;

            // Nothing reached the child, so the seen-history checkpoint must
            // stay put: the next request resends the full history.
            if outcome.end == TurnEnd::CancelledBeforeSend {
                if adopt {
                    child.restore_wakes(wakes);
                }
                return;
            }

            // A prompt still queued when the child died never reached its
            // transcript; the next request carries it again.
            if !(outcome.prompt_unseen && matches!(outcome.end, TurnEnd::Exited(_))) {
                state.seeded = true;
                state.history = Some(SeenHistory::new(&messages, outcome.native_history));
            }
            if let Some(session_id) = outcome.session_id {
                state.resume_id = Some(session_id);
            }
            if !outcome.child_usable
                && let Some(dead) = state.child.take()
            {
                state.resume_id = Some(dead.session_id().to_string());
                // Output it still held dies with it; its wakes must say so.
                self.retire_child(&dead).await;
            }
            match outcome.end {
                TurnEnd::Finished
                | TurnEnd::Cancelled
                | TurnEnd::CancelledBeforeSend
                | TurnEnd::RateLimited => return,
                TurnEnd::Exited(_) if adopt && !outcome.produced_output => {
                    // The turn to adopt died with the child; a retry would send
                    // the wake to a new one as a prompt. Once adopted output
                    // was shown, the exit below reports the failure instead.
                    let _ = out
                        .send(Ok(StreamEvent::MessageEnd {
                            stop_reason: Some(jcode_message_types::NO_REPLY_STOP_REASON.into()),
                        }))
                        .await;
                    return;
                }
                TurnEnd::Exited(tail) => {
                    if attempt == 0 && !outcome.produced_output {
                        jcode_base::logging::warn(&format!(
                            "Claude Code exited mid-turn, restarting with --resume: {tail}"
                        ));
                        continue;
                    }
                    let detail = if tail.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", tail.trim())
                    };
                    let _ = out
                        .send(Ok(StreamEvent::Error {
                            message: format!("Claude Code exited unexpectedly{detail}"),
                            retry_after_secs: None,
                        }))
                        .await;
                    return;
                }
            }
        }
    }
}
