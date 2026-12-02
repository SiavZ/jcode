// Purpose: Hold turns Claude Code starts on its own and hand them to the jcode turn that adopts them.
//! Turns Claude Code starts on its own.
//!
//! When a background task finishes (or a monitor fires) between jcode turns,
//! Claude Code runs a follow-up turn nobody prompted. No jcode turn listens
//! then, so its lines are held here and the jcode session is woken. The woken
//! turn adopts them: it shows the output and answers the held tool requests
//! instead of sending a prompt of its own.

use serde_json::Value;
use std::time::Duration;

/// Message of the jcode turn that adopts a self-started turn.
pub const WAKE_MESSAGE: &str = "Claude Code continued on its own after a background task event.";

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

/// Whether a jcode turn's new input is only wakes from `issued` (plus
/// reminders jcode adds), so it must adopt instead of prompting. The matched
/// tokens are taken out of `issued` and returned.
pub fn take_wake(texts: &[String], issued: &mut Vec<String>) -> Option<Vec<String>> {
    let mut matched = Vec::new();
    // Queued wakes of one source arrive joined by blank lines. A reminder
    // block may span paragraphs, so it is skipped whole.
    let notices = texts
        .iter()
        .filter(|text| !text.trim_start().starts_with("<system-reminder>"));
    for part in notices.flat_map(|text| text.split("\n\n")) {
        if part.trim().is_empty() || part.trim_start().starts_with("<system-reminder>") {
            continue;
        }
        matched.push(issued.iter().position(|token| is_wake_text(part, token))?);
    }
    if matched.is_empty() {
        return None;
    }
    matched.sort_unstable();
    matched.dedup();
    Some(
        matched
            .into_iter()
            .rev()
            .map(|index| issued.remove(index))
            .collect(),
    )
}

/// The wake alone, or behind one `[...]` tag such as a client's timestamp.
fn is_wake_text(text: &str, token: &str) -> bool {
    let Some(prefix) = text.trim().strip_suffix(wake_message(token).as_str()) else {
        return false;
    };
    let prefix = prefix.trim_end();
    prefix.is_empty()
        || (prefix.starts_with('[') && prefix.ends_with(']') && prefix.matches('[').count() == 1)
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
        let issued = || vec!["t1".to_string(), "t2".to_string()];
        let wake = format!("[2026-12-02T07:08:46Z] {}", wake_message("t1"));
        let mut tokens = issued();
        assert_eq!(
            take_wake(std::slice::from_ref(&wake), &mut tokens),
            Some(vec!["t1".to_string()])
        );
        assert_eq!(tokens, vec!["t2"], "a used wake is spent");
        assert!(take_wake(std::slice::from_ref(&wake), &mut tokens).is_none());
        let mut tokens = issued();
        let reminder = "<system-reminder>\nfirst\n\nsecond\n</system-reminder>";
        assert!(take_wake(&[wake.clone(), reminder.into()], &mut tokens).is_some());
        let joined = format!("{}\n\n{}", wake_message("t1"), wake_message("t2"));
        let mut tokens = issued();
        assert!(take_wake(&[joined], &mut tokens).is_some() && tokens.is_empty());
        for text in [
            format!("{wake}\n\nplease also fix the test"),
            "hello".to_string(),
            // Unissued token, the bare notice, or a user's tag in front.
            wake_message("t9"),
            WAKE_MESSAGE.to_string(),
            format!("What does \"{}\" mean?", wake_message("t1")),
            format!("[a] explain [b] {}", wake_message("t1")),
        ] {
            let mut tokens = issued();
            assert!(
                take_wake(std::slice::from_ref(&text), &mut tokens).is_none(),
                "{text}"
            );
            assert_eq!(tokens, issued(), "nothing spent: {text}");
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
