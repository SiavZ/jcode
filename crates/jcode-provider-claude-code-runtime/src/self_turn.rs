// Purpose: Hold unsolicited Claude turns and identify prompts that adopt or retire their wake tokens.
// Invariants: Bound retained wakes and refuse stale or abandoned requests without forwarding wake text.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn_tests.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/self_turn.rs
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
            self.lines.extend(self.limit_event.take());
        }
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
#[derive(Debug)]
pub struct WakeTokens {
    /// Starts every token sent here. Another start is of an earlier daemon
    /// process, whose lists are gone.
    owner: String,
    /// Held output still waits for these.
    live: Vec<String>,
    /// The child holding their output was replaced before showing it.
    lost: Vec<String>,
    /// A turn took these up and has not finished them. The session that ran
    /// it can go on; any other must be asked to, or the user told.
    unfinished: Vec<String>,
    /// Wakes of an earlier process a turn already took up.
    claimed: Vec<String>,
}

impl Default for WakeTokens {
    fn default() -> Self {
        Self {
            owner: uuid::Uuid::new_v4().simple().to_string(),
            live: Vec::new(),
            lost: Vec::new(),
            unfinished: Vec::new(),
            claimed: Vec::new(),
        }
    }
}

impl WakeTokens {
    pub fn new_token(&self) -> String {
        format!("{}{}", self.owner, uuid::Uuid::new_v4().simple())
    }

    /// `lost`: the issuing child is being replaced, so nothing can show it.
    pub fn issue(&mut self, token: String, lost: bool) {
        keep(if lost { &mut self.lost } else { &mut self.live }, [token]);
    }

    /// A turn took the held output, so wakes sent for it have nothing left.
    pub fn spend_all(&mut self) {
        keep(&mut self.unfinished, std::mem::take(&mut self.live));
    }

    /// The child holding the output of the live wakes is gone.
    pub fn lose_all(&mut self) {
        keep(&mut self.lost, std::mem::take(&mut self.live));
    }

    /// The turn that carried these wakes did not finish them.
    pub fn leave_unfinished(&mut self, wakes: Wakes) {
        keep(&mut self.unfinished, wakes.live);
        keep(&mut self.unfinished, wakes.lost);
    }

    /// Take what a turn left unfinished: it is finished, or its session gone.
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

    /// Whether an earlier process sent `token` and no turn took it up yet.
    /// Tokens from before `owner` existed are a bare uuid (32 characters).
    fn is_earlier(&self, token: &str) -> bool {
        token.len() >= 32
            && !token.starts_with(&self.owner)
            && !self.claimed.iter().any(|t| t == token)
    }

    /// Whether `text` is only wakes with nothing to show, to drop unrun.
    pub fn is_stale(&self, text: &str) -> bool {
        jcode_message_types::is_provider_wake(text)
            && text
                .split("\n\n")
                .filter_map(provider_wake_token)
                .all(|token| {
                    !self.live.iter().chain(&self.lost).any(|t| t == token)
                        && !self.is_earlier(token)
                })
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

/// Take every wake out of a turn's input `texts`, so none reaches Claude Code
/// as a prompt. One of an earlier process is lost, once. A wake with an
/// unknown token (spent) has nothing to show and is dropped too.
pub fn split_wakes(texts: &mut Vec<String>, tokens: &mut WakeTokens) -> Wakes {
    let mut wakes = Wakes::default();
    let (mut found, mut other) = (false, false);
    for text in texts.iter_mut() {
        // A reminder block may span paragraphs, so it is kept whole.
        if text.trim_start().starts_with("<system-reminder>") {
            continue;
        }
        // Queued wakes of one source arrive joined by blank lines.
        let mut kept = Vec::new();
        for part in text.split("\n\n") {
            let Some(token) = provider_wake_token(part) else {
                other |=
                    !part.trim().is_empty() && !part.trim_start().starts_with("<system-reminder>");
                kept.push(part);
                continue;
            };
            found = true;
            for (from, to) in [
                (&mut tokens.live, &mut wakes.live),
                (&mut tokens.lost, &mut wakes.lost),
            ] {
                if let Some(index) = from.iter().position(|t| t == token) {
                    to.push(from.remove(index));
                }
            }
            if tokens.is_earlier(token) {
                keep(&mut tokens.claimed, [token.to_string()]);
                wakes.lost.push(token.to_string());
            }
        }
        *text = kept.join("\n\n");
    }
    texts.retain(|text| !text.trim().is_empty());
    wakes.only = found && !other;
    wakes
}

#[cfg(test)]
#[path = "self_turn_tests.rs"]
mod tests;
