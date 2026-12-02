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

    /// A jcode turn attaches: hand it the held lines. The bool says whether a
    /// self-started turn is held or still running.
    pub fn take_for_attach(&mut self) -> (Vec<Value>, bool) {
        let present = self.active || !self.lines.is_empty();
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
#[derive(Debug, Default)]
pub struct WakeTokens {
    /// Held output still waits for these.
    live: Vec<String>,
    /// The child holding their output was replaced before showing it.
    lost: Vec<String>,
}

impl WakeTokens {
    /// `lost`: the issuing child is being replaced, so nothing can show it.
    pub fn issue(&mut self, token: String, lost: bool) {
        keep(if lost { &mut self.lost } else { &mut self.live }, [token]);
    }

    /// A turn took the held output, so wakes sent for it have nothing left.
    pub fn spend_all(&mut self) {
        self.live.clear();
    }

    /// The child holding the output of the live wakes is gone.
    pub fn lose_all(&mut self) {
        let live = std::mem::take(&mut self.live);
        keep(&mut self.lost, live);
    }

    /// Give back wakes whose turn never reached the child.
    pub fn restore(&mut self, wakes: Wakes) {
        keep(&mut self.live, wakes.live);
        keep(&mut self.lost, wakes.lost);
    }

    /// Whether `text` is only wakes with nothing to show, to drop unrun.
    pub fn is_stale(&self, text: &str) -> bool {
        jcode_message_types::is_provider_wake(text)
            && text
                .split("\n\n")
                .filter_map(provider_wake_token)
                .all(|token| !self.live.iter().chain(&self.lost).any(|t| t == token))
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
/// as a prompt. A wake with an unknown token (spent, or from before a
/// restart) has nothing to show and is dropped too.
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
        }
        *text = kept.join("\n\n");
    }
    texts.retain(|text| !text.trim().is_empty());
    wakes.only = found && !other;
    wakes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn started() -> Value {
        json!({"type": "command_lifecycle", "state": "started", "command_uuid": "n1"})
    }

    #[test]
    fn idle_noise_is_not_held() {
        let mut turns = SelfTurns::default();
        let end = json!({"type": "command_lifecycle", "state": "completed", "idle": true});
        assert!(turns.route_detached(end, || panic!("no wake")).0.is_some());
        let ping = json!({"type": "rate_limit_event"});
        assert!(turns.route_detached(ping, || panic!("no wake")).0.is_some());
        assert!(!turns.take_for_attach().1);
    }

    #[test]
    fn self_started_turn_is_held_woken_once_and_adopted() {
        let mut turns = SelfTurns::default();
        let mut wakes = 0;
        let (idle, armed) = turns.route_detached(started(), || {
            wakes += 1;
            true
        });
        assert!(idle.is_none() && armed == Some(1));
        let ask = json!({"type": "control_request", "request": {"subtype": "can_use_tool"}});
        assert!(
            turns
                .route_detached(ask, || panic!("woken twice"))
                .0
                .is_none()
        );
        let (_, armed) = turns.route_detached(json!({"type": "result"}), || panic!());
        assert!(armed.is_none());
        assert_eq!(wakes, 1);

        let (lines, present) = turns.take_for_attach();
        assert!(present);
        assert_eq!(lines.len(), 3);
        assert!(turns.abandon(1).is_empty(), "adopted turns are not refused");
    }

    #[test]
    fn unadopted_tool_requests_are_refused_after_the_wait() {
        let mut turns = SelfTurns::default();
        turns.route_detached(started(), || true);
        let ask = json!({"type": "control_request", "request_id": "r1"});
        turns.route_detached(ask.clone(), || true);
        let delta = json!({"type": "stream_event"});
        turns.route_detached(delta.clone(), || true);
        assert!(turns.abandon(0).is_empty(), "stale timer");
        assert_eq!(turns.abandon(1), vec![ask.clone()]);
        // Unadopted, token deltas are no longer kept, nor passed on once
        // adopted, until the turn's result.
        turns.route_detached(delta.clone(), || true);
        assert!(!turns.drops(&json!({"type": "assistant"})));
        assert!(turns.drops(&delta));
        // Later requests of the same turn are refused at once.
        assert_eq!(turns.route_detached(ask.clone(), || true).0, Some(ask));
        // The rest is still shown by the next turn.
        assert_eq!(turns.take_for_attach().0, vec![started()]);
    }

    #[test]
    fn abandoned_turns_wake_again_and_keep_bounded_output() {
        let mut turns = SelfTurns::default();
        turns.route_detached(started(), || true);
        turns.route_detached(json!({"type": "result"}), || true);
        // A later turn joins the wake on its way and keeps its deadline.
        let (_, armed) = turns.route_detached(started(), || panic!("no second wake"));
        assert_eq!(armed, None);
        for _ in 0..ABANDONED_KEEP + 50 {
            turns.route_detached(json!({"type": "assistant"}), || true);
        }
        turns.abandon(1);
        assert_eq!(turns.lines.len(), ABANDONED_KEEP);
        turns.route_detached(json!({"type": "assistant"}), || panic!("no wake"));
        assert_eq!(turns.lines.len(), ABANDONED_KEEP, "trimmed as it arrives");
        turns.route_detached(json!({"type": "result"}), || true);
        // The next self-started turn asks for a new wake.
        let mut wakes = 0;
        let (_, armed) = turns.route_detached(started(), || {
            wakes += 1;
            true
        });
        assert_eq!((wakes, armed), (1, Some(2)));
    }

    #[test]
    fn limit_event_right_before_a_self_started_turn_is_part_of_it() {
        let mut turns = SelfTurns::default();
        let limit = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected"}});
        assert!(turns.route_detached(limit.clone(), || panic!()).0.is_some());
        turns.route_detached(json!({"type": "assistant"}), || true);
        assert_eq!(turns.take_for_attach().0[0], limit);
        // One followed by anything else is not.
        let mut turns = SelfTurns::default();
        turns.route_detached(limit, || panic!());
        turns.route_detached(json!({"type": "system"}), || panic!());
        turns.route_detached(json!({"type": "assistant"}), || true);
        assert_eq!(
            turns.take_for_attach().0,
            vec![json!({"type": "assistant"})]
        );
    }

    #[test]
    fn limit_event_after_held_turns_goes_last() {
        let mut turns = SelfTurns::default();
        turns.route_detached(started(), || true);
        turns.route_detached(json!({"type": "result"}), || true);
        let limit = json!({"type": "rate_limit_event"});
        turns.route_detached(limit.clone(), || panic!());
        let (lines, present) = turns.take_for_attach();
        assert!(present);
        assert_eq!(lines.last(), Some(&limit));
        // Routed back unread, it waits for the next turn again.
        turns.route_detached(limit.clone(), || panic!());
        turns.route_detached(json!({"type": "assistant"}), || true);
        assert_eq!(turns.take_for_attach().0[0], limit);
    }

    #[test]
    fn no_session_means_answer_idle() {
        let mut turns = SelfTurns::default();
        assert!(turns.route_detached(started(), || false).0.is_some());
    }

    #[test]
    fn attached_lines_are_tagged_until_the_self_started_result() {
        let mut turns = SelfTurns::default();
        turns.route_detached(started(), || true);
        turns.take_for_attach();
        assert!(turns.deliver_attached(&json!({"type": "assistant"})));
        assert!(turns.deliver_attached(&json!({"type": "result"})));
        assert!(!turns.deliver_attached(&json!({"type": "assistant"})));
    }

    #[test]
    fn leftover_turn_after_detach_is_woken_again() {
        let mut turns = SelfTurns::default();
        turns.route_detached(started(), || true);
        turns.take_for_attach();
        // The adopting turn ended at an earlier result; this one is still running.
        assert_eq!(turns.after_detach(|| true), Ok(Some(2)));
        assert_eq!(turns.after_detach(|| panic!("already pending")), Ok(None));
    }

    #[test]
    fn wake_input_detection() {
        let issued = || {
            let mut tokens = WakeTokens::default();
            tokens.issue("t1".into(), false);
            tokens.issue("t2".into(), false);
            tokens
        };
        let split = |texts: &[String], tokens: &mut WakeTokens| {
            let mut texts = texts.to_vec();
            let wakes = split_wakes(&mut texts, tokens);
            (wakes, texts)
        };
        let wake = format!("[2026-12-02T07:08:46Z] {}", wake_message("t1"));
        let mut tokens = issued();
        let (wakes, rest) = split(std::slice::from_ref(&wake), &mut tokens);
        assert_eq!(
            (wakes.live, wakes.only, rest),
            (vec!["t1".into()], true, vec![])
        );
        assert_eq!(tokens.live, vec!["t2"], "a used wake is spent");
        assert!(tokens.is_stale(&wake) && !tokens.is_stale(&wake_message("t2")));
        // A spent wake still adopts (nothing), and is never sent as a prompt.
        let (wakes, rest) = split(std::slice::from_ref(&wake), &mut tokens);
        assert!(wakes.only && wakes.live.is_empty() && rest.is_empty());
        let mut tokens = issued();
        let reminder = "<system-reminder>\nfirst\n\nsecond\n</system-reminder>";
        let (wakes, rest) = split(&[wake.clone(), reminder.into()], &mut tokens);
        assert!(wakes.only && rest == [reminder]);
        let joined = format!("{}\n\n{}", wake_message("t1"), wake_message("t2"));
        let mut tokens = issued();
        assert!(split(&[joined], &mut tokens).0.only && tokens.live.is_empty());
        // A wake beside a real prompt is stripped and its token spent.
        let mut tokens = issued();
        let (wakes, rest) = split(&[wake.clone(), "fix the test".into()], &mut tokens);
        assert_eq!(
            (wakes.only, wakes.live, rest),
            (false, vec!["t1".into()], vec!["fix the test".into()])
        );
        let (wakes, rest) = split(&[format!("{}\n\nplease", wake_message("t2"))], &mut tokens);
        assert_eq!(
            (wakes.only, wakes.live, rest),
            (false, vec!["t2".into()], vec!["please".into()])
        );
        // The child holding a wake's output was replaced, or was being
        // replaced when it sent the wake.
        let mut tokens = issued();
        tokens.lose_all();
        tokens.issue("t3".into(), true);
        tokens.spend_all();
        assert!(!tokens.is_stale(&wake) && !tokens.is_stale(&wake_message("t3")));
        assert_eq!(
            split(std::slice::from_ref(&wake), &mut tokens).0.lost,
            vec!["t1"]
        );
        for text in [
            "hello".to_string(),
            // The bare notice, or a user's text or tags around it.
            WAKE_MESSAGE.to_string(),
            format!("What does \"{}\" mean?", wake_message("t1")),
            format!("[a] explain [b] {}", wake_message("t1")),
        ] {
            let mut tokens = issued();
            let (wakes, rest) = split(std::slice::from_ref(&text), &mut tokens);
            assert_eq!(
                (wakes, rest),
                (Wakes::default(), vec![text.clone()]),
                "{text}"
            );
            assert_eq!(tokens.live, issued().live, "nothing spent: {text}");
            assert!(!tokens.is_stale(&text), "{text}");
        }
    }

    #[test]
    fn background_subagent_lines_do_not_start_a_turn() {
        let mut turns = SelfTurns::default();
        let sub = json!({"type": "assistant", "parent_tool_use_id": "toolu_agent"});
        assert!(turns.route_detached(sub, || panic!("no wake")).0.is_some());
        let ask = json!({"type": "control_request", "request": {"subtype": "can_use_tool"}});
        assert!(turns.route_detached(ask, || panic!("no wake")).0.is_some());
        let own = json!({"type": "assistant", "parent_tool_use_id": null});
        assert_eq!(turns.route_detached(own, || true).1, Some(1));
    }
}
