// Purpose: Hold unsolicited Claude turns and identify prompts that adopt or retire their wake tokens.
// Invariants: Bound retained wakes and refuse stale or abandoned requests without forwarding wake text.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn_tests.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn_tests.rs
// └── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// Purpose: Hold turns Claude Code starts on its own and hand them to the jcode turn that adopts them.
//! Turns Claude Code starts on its own.
//!
//! When a background task finishes (or a monitor fires) between jcode turns,
//! Claude Code runs a follow-up turn nobody prompted. No jcode turn listens
//! then, so its lines are held here and the jcode session is woken. The woken
//! turn adopts them: it shows the output and answers the held tool requests
//! instead of sending a prompt of its own.

use jcode_message_types::{PROVIDER_WAKE_MESSAGE as WAKE_MESSAGE, provider_wake_token};
use serde_json::Value;
use std::time::Duration;

/// Wakes kept per kind; wakes nobody delivers (e.g. external wake mode) must not pile up.
const WAKES_KEPT: usize = 16;

/// How long held tool requests wait for an adopting turn before they are refused.
pub const ADOPT_WAIT: Duration = Duration::from_secs(45);

/// Lines an abandoned turn keeps for the next jcode turn to show; older ones
/// are dropped, so turns nobody adopts cannot grow the buffer without bound.
const ABANDONED_KEEP: usize = 200;

#[derive(Default)]
pub struct SelfTurns {
    lines: Vec<Value>,
    /// A self-started turn is running (its `result` has not arrived).
    active: bool,
    /// A wake for the held lines is on its way to the jcode session.
    wake_pending: bool,
    /// Nobody adopted the turn in time; its tool requests are refused.
    abandoned: bool,
    /// The turn was abandoned with token deltas dropped, so until its
    /// `result` none are passed on: a message cut mid-stream would show its
    /// tail and then its full `assistant` line again.
    partials_off: bool,
    /// A `rate_limit_event` just before a self-started turn's first line. The
    /// CLI reports a rejection that way, so the turn begins with it.
    limit_event: Option<Value>,
    /// The newest self-started turn did, or may have done, more than talk.
    pub acted: bool,
    generation: u64,
}

/// Whether a line, arriving while no jcode turn listens, means Claude Code is
/// running a top-level turn, which always ends with a `result`. Trailing lines
/// of a finished turn (its `command_lifecycle` end state, background
/// bookkeeping) do not, nor does a background subagent's work: its lines carry
/// `parent_tool_use_id`, and it ends with no `result` of its own, so holding
/// for it would keep the jcode session busy for as long as the subagent runs.
/// Its tool requests are answered idle instead.
fn starts_turn(line: &Value) -> bool {
    match line["type"].as_str() {
        Some("stream_event" | "assistant" | "user") => line["parent_tool_use_id"].is_null(),
        Some("command_lifecycle") => line["state"] == "started",
        _ => false,
    }
}

fn is(line: &Value, kind: &str) -> bool {
    line["type"].as_str() == Some(kind)
}

/// Whether a line of a turn only says something. Any other may
/// have acted: a tool (also one still being written), a subagent, a request to
/// jcode, or a kind of line not known here.
pub(crate) fn only_talks(line: &Value) -> bool {
    let says = |block: &Value| {
        let kind = block["type"].as_str();
        matches!(kind, Some("text" | "thinking" | "redacted_thinking"))
    };
    if !line["parent_tool_use_id"].is_null() || !line["error"].is_null() {
        return false;
    }
    match line["type"].as_str() {
        Some("command_lifecycle" | "rate_limit_event") => true,
        Some("system") => matches!(
            line["subtype"].as_str(),
            Some(
                "init" | "status" | "api_retry" | "task_notification" | "background_tasks_changed"
            )
        ),
        Some("assistant" | "user") => {
            let content = &line["message"]["content"];
            let blocks = content.as_array();
            content.is_string() || blocks.is_some_and(|blocks| blocks.iter().all(says))
        }
        Some("stream_event") => {
            let event = &line["event"];
            match event["type"].as_str() {
                Some("content_block_start") => says(&event["content_block"]),
                Some("content_block_delta") => event["delta"]["type"] != "input_json_delta",
                Some(
                    "message_start" | "message_delta" | "message_stop" | "content_block_stop"
                    | "ping",
                ) => true,
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether a follow-up ended well at this line. `None`: it neither starts nor
/// ends one.
pub fn follow_up_done(line: &Value) -> Option<bool> {
    let ended = is(line, "result");
    (ended || starts_turn(line))
        .then(|| ended && line["subtype"] == "success" && line["is_error"] != true)
}

impl SelfTurns {
    /// Route a line no jcode turn listens to. `wake` asks the jcode session for
    /// an adopting turn and returns false when there is no session to wake.
    /// Returns the line when it must be answered idle, and the generation to
    /// time out when a new self-started turn began.
    pub fn route_detached(
        &mut self,
        line: Value,
        wake: impl FnOnce() -> bool,
    ) -> (Option<Value>, Option<u64>) {
        let mut armed = None;
        if !self.active {
            if !starts_turn(&line) {
                // Only an event right before the turn belongs to it.
                self.limit_event = is(&line, "rate_limit_event").then(|| line.clone());
                return (Some(line), None);
            }
            // Turns joining a wake already on its way keep its deadline.
            if !self.wake_pending {
                if !wake() {
                    self.limit_event = None;
                    return (Some(line), None);
                }
                self.wake_pending = true;
                self.abandoned = false;
                self.generation += 1;
                armed = Some(self.generation);
            }
            self.active = true;
            self.acted = false;
            self.lines.extend(self.limit_event.take());
        }
        self.acted |= !only_talks(&line);
        if is(&line, "result") {
            self.active = false;
            self.partials_off = false;
        }
        if self.abandoned && is(&line, "control_request") {
            return (Some(line), armed);
        }
        // Unadopted, token deltas are not kept: the `assistant` lines carry
        // the text.
        if !(self.partials_off && is(&line, "stream_event")) {
            self.lines.push(line);
        }
        if self.abandoned && self.lines.len() > ABANDONED_KEEP {
            self.lines.remove(0);
        }
        (None, armed)
    }

    /// A line goes to an attached jcode turn. True when it belongs to a turn
    /// Claude Code started on its own.
    pub fn deliver_attached(&mut self, line: &Value) -> bool {
        let own = self.active;
        self.acted |= own && !only_talks(line);
        if own && is(line, "result") {
            self.active = false;
            self.partials_off = false;
        }
        own
    }

    /// Whether an attached line is a token delta of an abandoned turn, to be
    /// dropped (see `partials_off`).
    pub fn drops(&self, line: &Value) -> bool {
        self.partials_off && self.active && is(line, "stream_event")
    }

    /// Whether a self-started turn that has not ended may have done more than
    /// talk. `None`: there is no such turn.
    pub fn running(&self) -> Option<bool> {
        self.active.then_some(self.acted)
    }

    /// A later interrupted turn must not hide an earlier result.
    pub(crate) fn has_completed(&self) -> bool {
        self.lines.iter().any(|line| is(line, "result"))
    }

    /// Whether a self-started turn is held or still running.
    pub fn holds(&self) -> bool {
        self.active || !self.lines.is_empty()
    }

    /// A jcode turn attaches: hand it the held lines. The bool says whether a
    /// self-started turn is held or still running.
    pub fn take_for_attach(&mut self) -> (Vec<Value>, bool) {
        let present = self.holds();
        self.wake_pending = false;
        self.abandoned = false;
        let mut lines = std::mem::take(&mut self.lines);
        // Last, after every held turn's result: a turn that ends at one
        // leaves it unread, and it is routed back to wait for its own turn.
        lines.extend(self.limit_event.take());
        (lines, present)
    }

    /// The process died. A follow-up whose every line a turn already read has
    /// nothing left to show, and that turn says how it ended, so no wake asks
    /// for it again. Lines left unread still do.
    pub fn died(&mut self) {
        self.active &= !self.lines.is_empty();
    }

    /// The jcode turn detached. Lines it left unread were routed back first;
    /// if a self-started turn is still held with no wake on its way, wake again.
    /// Returns the generation to time out, or the requests to refuse when
    /// nothing can be woken.
    pub fn after_detach(&mut self, wake: impl FnOnce() -> bool) -> Result<Option<u64>, Vec<Value>> {
        if self.wake_pending || (!self.active && self.lines.is_empty()) {
            return Ok(None);
        }
        if wake() {
            self.wake_pending = true;
            self.abandoned = false;
            self.generation += 1;
            Ok(Some(self.generation))
        } else {
            self.wake_pending = true;
            Err(self.abandon(self.generation))
        }
    }

    /// The adoption wait for `generation` ran out. Refuse its held tool
    /// requests (and later ones of the same turn) so Claude Code is not stuck.
    pub fn abandon(&mut self, generation: u64) -> Vec<Value> {
        if generation != self.generation || !self.wake_pending {
            return Vec::new();
        }
        self.abandoned = true;
        self.partials_off = true;
        // Lines are dropped from here on, so nothing vouches for the turn.
        self.acted = true;
        // The wake went unanswered; the next self-started turn sends a new one.
        self.wake_pending = false;
        let (refused, mut kept): (Vec<Value>, Vec<Value>) = std::mem::take(&mut self.lines)
            .into_iter()
            .filter(|line| !is(line, "stream_event"))
            .partition(|line| is(line, "control_request"));
        kept.drain(..kept.len().saturating_sub(ABANDONED_KEEP));
        self.lines = kept;
        refused
    }
}

/// The wake for one self-started turn. The token makes it one only the child
/// that sent it recognizes, so no user text is mistaken for it.
pub fn wake_message(token: &str) -> String {
    format!("{WAKE_MESSAGE} (wake {token})")
}

/// Tokens of wakes a provider sent; they outlive the child that sent them.
#[derive(Debug, Default)]
pub struct WakeTokens {
    /// Held output still waits for these.
    live: Vec<String>,
    /// The child holding their output was replaced before showing it.
    lost: Vec<String>,
    /// A turn took these up and their follow-up has not ended well. The
    /// session that ran it can go on; any other must be asked to, or the user
    /// told.
    unfinished: Vec<String>,
    /// Lost ones jcode took back after a restart: it checked that its history
    /// still ends with them. That holds for the next turn alone.
    restored: Vec<String>,
}

impl WakeTokens {
    /// `lost`: the issuing child is being replaced, so nothing can show it.
    pub fn issue(&mut self, token: String, lost: bool) {
        keep(if lost { &mut self.lost } else { &mut self.live }, [token]);
    }

    /// A turn took the held output, so wakes sent for it have nothing left.
    /// They are unfinished until their follow-up's own `result` says otherwise.
    pub fn spend_all(&mut self) {
        keep(&mut self.unfinished, std::mem::take(&mut self.live));
    }

    /// The child holding the output of the live wakes is gone.
    pub fn lose_all(&mut self) {
        keep(&mut self.lost, std::mem::take(&mut self.live));
    }

    /// A turn took these up; their follow-up has not ended well (yet).
    pub fn leave_unfinished(&mut self, wakes: Vec<String>) {
        keep(&mut self.unfinished, wakes);
    }

    /// Their follow-up only talked and died beside a prompt. They are still in
    /// jcode's queue, and their own turn goes on with it.
    pub fn lose(&mut self, wakes: Vec<String>) {
        self.unfinished.retain(|token| !wakes.contains(token));
        keep(&mut self.lost, wakes);
    }

    /// Wakes in jcode's queue that no turn took up yet.
    pub fn queued(&self) -> Vec<String> {
        self.live.clone()
    }

    /// Take what is unfinished: it is finished, stopped, or its session gone.
    pub fn take_unfinished(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unfinished)
    }

    /// Take every wake not finished: one continuation answers them all, or
    /// they are of a branch jcode's history left (e.g. by a rewind) and
    /// dropped. Not given back, they are unknown.
    pub fn take_lost(&mut self) -> Vec<String> {
        let mut lost = std::mem::take(&mut self.lost);
        lost.append(&mut self.unfinished);
        lost
    }

    /// Give back wakes whose turn never reached the child.
    pub fn restore(&mut self, wakes: Wakes) {
        keep(&mut self.live, wakes.live);
        keep(&mut self.lost, wakes.lost);
    }

    /// The process that sent the wakes in `text` died with its daemon before
    /// their follow-up did anything, so they are lost, not spent.
    pub fn take_back(&mut self, text: &str) {
        if self.is_stale(text) && !self.is_unfinished(text) {
            let tokens = text.split("\n\n").filter_map(provider_wake_token);
            let tokens: Vec<_> = tokens.map(String::from).collect();
            keep(&mut self.restored, tokens.clone());
            keep(&mut self.lost, tokens);
        }
    }

    /// Take the wakes jcode vouched for: a turn begins, or the user left the
    /// conversation they are of.
    pub fn take_restored(&mut self) -> Vec<String> {
        std::mem::take(&mut self.restored)
    }

    /// Whether `text` is only wakes with nothing to show, to drop unrun.
    pub fn is_stale(&self, text: &str) -> bool {
        jcode_message_types::is_provider_wake(text)
            && text
                .split("\n\n")
                .filter_map(provider_wake_token)
                .all(|token| !self.live.iter().chain(&self.lost).any(|t| t == token))
    }

    /// Whether `text` has a wake a turn left unfinished.
    pub fn is_unfinished(&self, text: &str) -> bool {
        text.split("\n\n")
            .filter_map(provider_wake_token)
            .any(|token| self.unfinished.iter().any(|t| t == token))
    }
}

fn keep(tokens: &mut Vec<String>, new: impl IntoIterator<Item = String>) {
    tokens.extend(new);
    tokens.drain(..tokens.len().saturating_sub(WAKES_KEPT));
}

/// Wakes taken out of a turn's input.
#[derive(Debug, Default, PartialEq)]
pub struct Wakes {
    pub live: Vec<String>,
    pub lost: Vec<String>,
    /// The input was only wakes (plus reminders jcode adds), so the turn
    /// adopts instead of prompting.
    pub only: bool,
}

/// Whether a turn's input is only wakes (plus reminders jcode adds), so that it
/// adopts instead of prompting.
pub fn only_wakes(texts: &[String]) -> bool {
    let reminder = |text: &str| text.trim_start().starts_with("<system-reminder>");
    let texts = texts.iter().filter(|text| !reminder(text));
    let mut parts = texts
        .flat_map(|text| text.split("\n\n"))
        .filter(|part| !part.trim().is_empty() && !reminder(part))
        .peekable();
    parts.peek().is_some() && parts.all(|part| provider_wake_token(part).is_some())
}

/// Take every wake out of a turn's input `texts`, so none reaches Claude Code
/// as a prompt. A wake with an unknown token (spent, or from before a
/// restart) has nothing to show and is dropped too.
pub fn split_wakes(texts: &mut Vec<String>, tokens: &mut WakeTokens) -> Wakes {
    let mut wakes = Wakes {
        only: only_wakes(texts),
        ..Wakes::default()
    };
    for text in texts.iter_mut() {
        // A reminder block may span paragraphs, so it is kept whole.
        if text.trim_start().starts_with("<system-reminder>") {
            continue;
        }
        // Queued wakes of one source arrive joined by blank lines.
        let mut kept = Vec::new();
        for part in text.split("\n\n") {
            let Some(token) = provider_wake_token(part) else {
                kept.push(part);
                continue;
            };
            for (from, to) in [
                (&mut tokens.live, &mut wakes.live),
                (&mut tokens.lost, &mut wakes.lost),
            ] {
                if let Some(index) = from.iter().position(|t| t == token) {
                    to.push(from.remove(index));
                }
            }
        }
        *text = kept.join("\n\n");
    }
    texts.retain(|text| !text.trim().is_empty());
    wakes
}

#[cfg(test)]
#[path = "self_turn_tests.rs"]
mod tests;
