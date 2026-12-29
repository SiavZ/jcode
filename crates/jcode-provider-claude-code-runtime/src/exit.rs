// Purpose: Decide in one place what follows when the Claude Code process of a turn died.
// Invariants: Send a prompt again only when it is proven unread, and never go on with a follow-up that may have acted.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
//! After the Claude Code process of a turn died.
//!
//! Two facts decide: what became of the prompt, and how far Claude Code's own
//! follow-up got.

use std::sync::atomic::Ordering;

use anyhow::Result;
use jcode_message_types::StreamEvent;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::process::ChildHandle;
use crate::prompt::{FOLLOW_UP_DIED, PROMPT_UNREAD};
use crate::self_turn::{follow_up_done, only_talks};

/// What became of a turn's prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// The turn has none, it only shows a follow-up.
    None,
    /// Proven unread: it could not be written, or the CLI names the prompts it
    /// starts and did not name this one.
    Unsent,
    /// Written, and nothing proves that it did not run.
    MayHaveRun,
}

/// How far a follow-up got that Claude Code started on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUp {
    /// There is none, or it reached its own end.
    None,
    Talked,
    /// It used a tool or asked jcode for something, or may have.
    Acted,
}

impl FollowUp {
    /// Its state after one more `line`.
    pub(crate) fn after(self, line: &Value) -> Self {
        let starts_or_ends = follow_up_done(line).is_some();
        if line["type"] == "result" || self == Self::None && !starts_or_ends {
            Self::None
        } else if self == Self::Acted || !only_talks(line) {
            Self::Acted
        } else {
            Self::Talked
        }
    }
}

/// A turn whose process died.
pub(crate) struct Exit {
    pub prompt: Prompt,
    pub follow_up: FollowUp,
    /// The user saw output of the turn.
    pub shown: bool,
    /// Something in the turn did, or may have done, more than talk.
    pub acted: bool,
    /// A transcript can name the prompt to the next process.
    pub nameable: bool,
    /// The follow-up's own session can go on from what the user saw.
    pub continuous: bool,
    /// jcode already went on by itself after the exit before this one.
    pub went_on: bool,
    /// Another process may take over: this is the turn's first exit, the user
    /// sent nothing into it, and jcode did not stop the process on purpose.
    pub replaceable: bool,
}

impl Exit {
    /// Whether another process takes the turn over.
    pub(crate) fn recovers(&self) -> bool {
        self.replaceable
            && match (self.prompt, self.follow_up) {
                (Prompt::Unsent, _) => true,
                (Prompt::MayHaveRun, FollowUp::None) => !self.shown && !self.acted && self.nameable,
                (Prompt::MayHaveRun, _) | (Prompt::None, FollowUp::Acted) => false,
                (Prompt::None, _) => !self.went_on && (!self.shown || self.continuous),
            }
    }

    /// Whether nothing goes on with the follow-up any more, so that its wakes
    /// still in jcode's queue ask for nothing.
    fn ends_follow_up(&self) -> bool {
        self.follow_up == FollowUp::Acted || self.prompt == Prompt::None && self.went_on
    }

    /// Settle the follow-up's wakes and tell the user what is lost. `queued`:
    /// those still in jcode's queue. Returns whether another process takes the
    /// turn over.
    pub(crate) async fn settle(
        &self,
        child: &ChildHandle,
        queued: Vec<String>,
        tail: &str,
        went_on: &mut bool,
        saved_unread: bool,
        out: &mpsc::Sender<Result<StreamEvent>>,
    ) -> bool {
        let recovers = self.recovers();
        let unsent = self.prompt == Prompt::Unsent;
        // The prompt is sent once more. A follow-up that only talked goes on
        // after it with its own wake. With none left, or after an action, it is
        // over and the user is told.
        let beside = recovers && unsent && self.follow_up != FollowUp::None;
        let goes_on = beside && self.follow_up == FollowUp::Talked && !queued.is_empty();
        if goes_on {
            *went_on = true;
            child.wake_tokens().lose(queued);
        } else if beside || self.ends_follow_up() {
            child.wake_tokens().take_unfinished();
        }
        if recovers {
            jcode_base::logging::warn(&format!(
                "Claude Code exited mid-turn, restarting with --resume: {tail}"
            ));
            if beside && !goes_on {
                let detail = FOLLOW_UP_DIED.into();
                let notice = StreamEvent::StatusDetail { detail };
                if out.send(Ok(notice)).await.is_err() {
                    jcode_base::logging::debug("Claude Code notice receiver closed");
                }
            }
            return true;
        }
        let unread = if !unsent {
            ""
        } else if saved_unread {
            PROMPT_UNREAD
        } else {
            "It did not read your last message. Please resend it."
        };
        if child.cannot_ask.load(Ordering::SeqCst) {
            let message = "Claude Code was stopped: an app that approves its tool calls attached, and it could not be told to ask for approval. Send a message to continue.";
            report(out, format!("{message} {unread}").trim().into()).await;
        } else {
            report_exit(out, format!("{unread} {tail}").trim()).await;
        }
        false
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

impl crate::ClaudeCodeProvider {
    /// Only a proven unread prompt may cross a failed delivery attempt.
    pub(super) fn preserve_unread(
        &self,
        state: &mut crate::SessionState,
        messages: &[jcode_message_types::Message],
        prior: &[usize],
        start: usize,
    ) -> bool {
        crate::history::Unread::record(messages, prior, start)
            .is_some_and(|proof| self.save_unread(state, proof).is_ok())
    }

    pub(super) async fn launch_failed(
        &self,
        state: &mut crate::SessionState,
        messages: &[jcode_message_types::Message],
        prior: &[usize],
        unread: Option<usize>,
        error: anyhow::Error,
        out: &mpsc::Sender<Result<StreamEvent>>,
    ) {
        if out.is_closed() {
            return;
        }
        let mut detail = format!("{error:#}");
        if let Some(start) = unread {
            // A failed launch read neither the fresh batch nor any earlier
            // claim. Preserve both, keeping the control timeout error intact.
            if !self.preserve_unread(state, messages, prior, start) {
                detail.push_str(" Please resend your unread message.");
            } else if !error.is::<crate::process::Unanswered>() {
                detail.push(' ');
                detail.push_str(PROMPT_UNREAD);
            }
        }
        report(out, detail).await;
    }

    /// Return the verified rows and the earliest safe start for fresh input.
    /// A restarted session without a resume hint otherwise groups a rejected
    /// request with the new one just because the two user rows are adjacent.
    pub(super) async fn claim_unread(
        &self,
        state: &mut crate::SessionState,
        messages: &[jcode_message_types::Message],
        cancelled: bool,
        out: &mpsc::Sender<Result<StreamEvent>>,
    ) -> Option<(Vec<usize>, usize)> {
        match self.take_unread(state) {
            Ok(Some(proof)) if !cancelled => {
                if let Some(indices) = proof.matching(messages) {
                    return Some((indices, 0));
                }
                let detail = "The conversation changed. Please resend any unread message.".into();
                if out
                    .send(Ok(StreamEvent::StatusDetail { detail }))
                    .await
                    .is_err()
                {
                    return None;
                }
                let newest = messages.iter().rposition(crate::history::is_input)?;
                return Some((Vec::new(), newest));
            }
            Ok(_) => {}
            Err(err) => {
                report(
                    out,
                    format!("Could not verify unread input. Please resend it. {err}"),
                )
                .await;
                return None;
            }
        }
        Some((Vec::new(), 0))
    }
}

impl ChildHandle {
    /// Whether it died by itself with output no turn has read, which this turn
    /// then does. `goes_on`: the turn would go on with a follow-up that only
    /// talked, whose session has what it said.
    pub(crate) fn left_unread(&self, goes_on: bool) -> bool {
        let turns = self.self_turns();
        !self.is_alive()
            && !self.retired.load(Ordering::Relaxed)
            && turns.holds()
            && !(goes_on && turns.running() == Some(false) && !turns.has_completed())
    }
}

impl crate::ClaudeCodeProvider {
    pub(super) async fn reconcile_input(
        &self,
        state: &mut crate::SessionState,
        messages: &[jcode_message_types::Message],
        has_hint: bool,
        scoped: bool,
    ) -> (usize, usize, Option<usize>, bool, bool) {
        use crate::history::after_earlier_prompts;
        let (mut continuous, mut cancelled) = (false, false);
        let retained = self.retained_messages(messages.len());
        let stopped = state.stopped_input(messages);
        let boundary = retained.max(stopped.unwrap_or(0));
        let (missing_start, mut resend_start, unanswered) = {
            let seen = state.history.as_ref().map(|history| {
                (
                    history.missing_start(messages),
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
                            (after_earlier_prompts(messages), 0, None)
                        }
                    }
                }
                // The first turn since a daemon restart (jcode names the
                // session it left): what ran before is not known here.
                None if stopped.is_some() || retained > 0 && !has_hint => {
                    (boundary, boundary, None)
                }
                None if has_hint || state.hint_spent => (after_earlier_prompts(messages), 0, None),
                None if scoped => (
                    messages
                        .iter()
                        .rposition(crate::history::is_input)
                        .unwrap_or(0),
                    0,
                    None,
                ),
                None => (0, 0, None),
            }
        };
        let missing_start = missing_start.max(boundary);
        resend_start = resend_start.max(boundary);

        (
            missing_start,
            resend_start,
            unanswered,
            continuous,
            cancelled,
        )
    }
}

pub(crate) async fn report_uncertain(
    out: &mpsc::Sender<Result<StreamEvent>>,
    input: &mut jcode_provider_core::InputAdmission,
) -> bool {
    let detail = "Delivery of an earlier Claude request is uncertain. Check what ran. Please resend it if still needed.";
    if out
        .send(Ok(StreamEvent::StatusDetail {
            detail: detail.into(),
        }))
        .await
        .is_err()
    {
        return false;
    }
    if let Err(error) = jcode_base::session::claude_input::acknowledge_notice(input) {
        drop(
            out.send(Err(jcode_base::session::SessionSaveError::wrap(error)))
                .await,
        );
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_prompt_and_follow_up_has_one_outcome() {
        use FollowUp::{Acted, Talked};
        // Recovers with nothing shown, with output shown, and after jcode
        // already went on by itself.
        for (prompt, follow_up, silent, shown, again) in [
            (Prompt::None, Talked, true, true, false),
            (Prompt::None, Acted, false, false, false),
            (Prompt::Unsent, FollowUp::None, true, true, true),
            (Prompt::Unsent, Talked, true, true, true),
            (Prompt::Unsent, Acted, true, true, true),
            (Prompt::MayHaveRun, FollowUp::None, true, false, true),
            (Prompt::MayHaveRun, Talked, false, false, false),
            (Prompt::MayHaveRun, Acted, false, false, false),
        ] {
            let recovers = |shown, went_on, replaceable| {
                let exit = Exit {
                    prompt,
                    follow_up,
                    shown,
                    acted: follow_up == Acted,
                    nameable: true,
                    continuous: true,
                    went_on,
                    replaceable,
                };
                exit.recovers()
            };
            let got = [(false, false), (true, false), (false, true)]
                .map(|(shown, went_on)| recovers(shown, went_on, true));
            assert_eq!(got, [silent, shown, again], "{prompt:?}, {follow_up:?}");
            assert!(!recovers(false, false, false), "{prompt:?}, {follow_up:?}");
        }
    }

    #[test]
    fn a_follow_up_has_acted_until_its_own_end() {
        let text = json!({"type": "assistant", "message": {"content": [{"type": "text"}]}});
        let tool = json!({"type": "assistant", "message": {"content": [{"type": "tool_use"}]}});
        let subagent = json!({"type": "assistant", "parent_tool_use_id": "toolu_1"});
        let result = json!({"type": "result", "subtype": "success"});
        let mut state = FollowUp::None;
        for (line, expected) in [
            (&subagent, FollowUp::None),
            (&text, FollowUp::Talked),
            (&tool, FollowUp::Acted),
            (&text, FollowUp::Acted),
            (&result, FollowUp::None),
            (&text, FollowUp::Talked),
            (&subagent, FollowUp::Acted),
        ] {
            state = state.after(line);
            assert_eq!(state, expected, "{line}");
        }
    }
}
