//! Purpose: Tell an opted-in client when each daemon turn runs, waits for quota and really ends.
//! Invariants: Only scoped identities change a state; an ended or replaced turn never reopens.
//! Outbound module/file tree:
//! src/cli/acp/turn_signal.rs
//! ├── src/cli/acp.rs
//! └── external: serde_json [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/turn_signal.rs
//! ├── src/cli/acp/daemon_events.rs
//! ├── src/cli/acp/prompt_execution.rs
//! ├── src/cli/acp/session_endpoints.rs
//! ├── src/cli/acp/session_wire.rs
//! ├── src/cli/acp/subscriptions.rs
//! └── src/cli/acp/wake_relay.rs
//!
//! The wire reader unwraps `turn_event`, so its consumers cannot see which turn
//! an event belongs to. It queues a signal next to the event that changed a
//! turn's state: a `ServerEvent::TurnEvent` left wrapped, which nothing else in
//! the unwrapped stream is. Whoever reads the stream writes it as `_jcode/turn`.
use super::*;
use crate::protocol::TurnIdentity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnState {
    Running,
    /// Parked for a provider limit; the daemon resumes the same turn.
    Waiting(Option<u64>),
    Ended,
}

type Change = (TurnIdentity, TurnState);

/// The one current turn of a session. The wire reader keeps one, and the
/// signals written to the client another, which a reattached session shares.
#[derive(Clone, Default)]
pub(super) struct TurnTracker {
    pub(super) last: Option<Change>,
    /// Runtime generations a later one replaced.
    retired: Vec<String>,
}

impl TurnTracker {
    /// The state changes `turn` entering `state` causes, in order. Empty for a
    /// repeat and for an ended or replaced turn.
    pub(super) fn advance(&mut self, turn: &TurnIdentity, state: TurnState) -> Vec<Change> {
        if self.retired.contains(&turn.runtime_generation) {
            return vec![];
        }
        let mut changes = Vec::new();
        let mut reported = false;
        if let Some((last, last_state)) = &self.last {
            if last == turn {
                if *last_state == TurnState::Ended || *last_state == state {
                    return vec![];
                }
                reported = true;
            } else {
                if last.runtime_generation != turn.runtime_generation {
                    self.retired.push(last.runtime_generation.clone());
                } else if turn.turn_id < last.turn_id {
                    return vec![];
                }
                if *last_state != TurnState::Ended {
                    changes.push((last.clone(), TurnState::Ended));
                }
            }
        }
        // The end of a turn never reported running closes nothing.
        if reported || state != TurnState::Ended {
            changes.push((turn.clone(), state));
        }
        self.last = Some((turn.clone(), state));
        changes
    }

    pub(super) fn open(&self) -> Option<&TurnIdentity> {
        self.last
            .as_ref()
            .filter(|(_, state)| *state != TurnState::Ended)
            .map(|(turn, _)| turn)
    }

    /// Close the open turn, if any.
    pub(super) fn close(&mut self) -> Vec<Change> {
        match self.open().cloned() {
            Some(turn) => self.advance(&turn, TurnState::Ended),
            None => vec![],
        }
    }

    /// One wire frame as the events its reader sees: the unwrapped event with
    /// its signals. An end follows the event, and a start its `TurnStarted`, so
    /// `hold_for_wake` decides before `running` goes out. Others precede it.
    pub(super) fn frame(&mut self, event: ServerEvent) -> Vec<ServerEvent> {
        let was_waiting = matches!(self.last, Some((_, TurnState::Waiting(_))));
        let change = match &event {
            // The turn active when this connection attached or asked for history.
            ServerEvent::TurnState {
                runtime_generation,
                turn_id,
                latest_turn_id,
                ..
            } => {
                let turn = TurnIdentity {
                    runtime_generation: runtime_generation.clone(),
                    turn_id: turn_id.unwrap_or(*latest_turn_id),
                };
                // A parked turn stays active; only its output shows a resume.
                let parked = was_waiting && self.open() == Some(&turn);
                match turn_id {
                    Some(_) if parked => None,
                    Some(_) => Some((turn, TurnState::Running)),
                    None => Some((turn, TurnState::Ended)),
                }
            }
            event => scoped_change(event),
        };
        let mut before = match &change {
            Some((turn, state)) => self.advance(turn, *state),
            None => vec![],
        };
        // Only this event's own turn waits for the event.
        let after = before.pop_if(|(turn, state)| {
            (*state == TurnState::Ended || matches!(event, ServerEvent::TurnStarted { .. }))
                && change.as_ref().is_some_and(|(own, _)| own == turn)
        });
        let resumed = before
            .last()
            .filter(|(_, state)| was_waiting && *state == TurnState::Running)
            .map(|(turn, _)| turn.clone())
            .filter(|_| matches!(event, ServerEvent::TurnEvent { .. }));
        let mut events: Vec<_> = before.into_iter().map(signal).collect();
        // The daemon announces a turn once. Announce its resume here: a client
        // without turn reports closed its run and needs a wake to see the rest.
        events.extend(resumed.map(|identity| ServerEvent::TurnStarted { identity }));
        events.push(super::super::commands::unwrap_turn_event(event));
        events.extend(after.map(signal));
        events
    }
}

/// What a scoped event says about its turn. Unscoped ends answer controls.
fn scoped_change(event: &ServerEvent) -> Option<Change> {
    match event {
        ServerEvent::TurnStarted { identity } => Some((identity.clone(), TurnState::Running)),
        ServerEvent::TurnEvent {
            identity, event, ..
        } => {
            let state = match event.as_ref() {
                ServerEvent::Error {
                    server_resumes: true,
                    retry_after_secs,
                    ..
                } => TurnState::Waiting(*retry_after_secs),
                ServerEvent::Done { .. }
                | ServerEvent::Error { .. }
                // An older daemon ends a cancelled turn with nothing else.
                | ServerEvent::Interrupted
                // The daemon drained a turn that published no terminal.
                | ServerEvent::TurnState { turn_id: None, .. } => TurnState::Ended,
                _ => TurnState::Running,
            };
            Some((identity.clone(), state))
        }
        _ => None,
    }
}

fn signal((identity, state): Change) -> ServerEvent {
    let event = match state {
        TurnState::Running => ServerEvent::TurnStarted {
            identity: identity.clone(),
        },
        TurnState::Waiting(retry_after_secs) => ServerEvent::Error {
            id: 0,
            message: String::new(),
            retry_after_secs,
            server_resumes: true,
        },
        TurnState::Ended => ServerEvent::Done { id: 0 },
    };
    ServerEvent::TurnEvent {
        identity,
        event: Box::new(event),
        usage_recovery: None,
    }
}

pub(super) fn is_signal(event: &ServerEvent) -> bool {
    matches!(event, ServerEvent::TurnEvent { .. })
}

pub(super) fn is_end_signal(event: &ServerEvent) -> bool {
    is_signal(event) && matches!(scoped_change(event), Some((_, TurnState::Ended)))
}

impl DaemonSession {
    /// The turn the client was told is open.
    pub(super) fn open_turn(&self) -> Option<TurnIdentity> {
        self.reported_turn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .open()
            .cloned()
    }

    /// The turn the daemon has open, for Stop. The client may not know it: a
    /// turn held for its wake, or a client without turn reports.
    pub(super) fn daemon_open_turn(&self) -> Option<TurnIdentity> {
        let turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.tracker.open().cloned()
    }

    /// Attach over `old` (a lost connection, or the session loaded again):
    /// carry on from what the client was told, not from what was still queued.
    pub(super) fn adopt_reported_turn(&mut self, old: &DaemonSession) {
        self.reported_turn = Arc::clone(&old.reported_turn);
        let reported = self
            .reported_turn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.turns
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .tracker = reported;
    }

    /// The daemon named no turn on attach, so none it knows can end the open one.
    pub(super) fn close_unnamed_turn(&self) -> Vec<ServerEvent> {
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.tracker.close().into_iter().map(signal).collect()
    }
}

impl AcpRuntime {
    /// Write a signal as `_jcode/turn`. A repeat or a stale one writes nothing.
    pub(super) async fn write_turn_signal(
        &self,
        session: &DaemonSession,
        signal: &ServerEvent,
    ) -> Result<()> {
        if !self.ext_enabled(jcode_ext::TURNS) {
            return Ok(());
        }
        let Some((turn, state)) = scoped_change(signal) else {
            return Ok(());
        };
        let changes = session
            .reported_turn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .advance(&turn, state);
        self.write_turn_changes(session, changes).await
    }

    /// Nothing reads this session any more: do not leave its turn open.
    pub(super) async fn end_reported_turn(&self, session: &DaemonSession) -> Result<()> {
        let changes = session
            .reported_turn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .close();
        self.write_turn_changes(session, changes).await
    }

    /// The client loaded a session it already had open, and may have dropped
    /// what it knew: tell it the open turn again.
    pub(super) async fn restate_open_turn(&self, session: &DaemonSession) -> Result<()> {
        let open = {
            let reported = session
                .reported_turn
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            reported.open().and(reported.last.clone())
        };
        self.write_turn_changes(session, open.into_iter().collect())
            .await
    }

    async fn write_turn_changes(
        &self,
        session: &DaemonSession,
        changes: Vec<Change>,
    ) -> Result<()> {
        let notes = changes
            .into_iter()
            .map(|(turn, state)| {
                let mut params = json!({"sessionId":session.session_id,
                "turn":{"generation":turn.runtime_generation,"id":turn.turn_id.to_string()},
                "state":match state {
                    TurnState::Running => "running",
                    TurnState::Waiting(_) => "waiting",
                    TurnState::Ended => "ended",
                }});
                if let TurnState::Waiting(Some(secs)) = state {
                    params["retryAfterSecs"] = json!(secs);
                }
                (jcode_ext::TURNS, "_jcode/turn", params)
            })
            .collect();
        self.write_ext_notes(notes).await
    }

    /// The end queued right behind a prompt's last event, so it reaches the
    /// client before the response. A resume queued next is not the prompt's.
    pub(super) async fn flush_turn_signals(&self, session: &DaemonSession) {
        while let Some(signal) = session.pop_turn_end() {
            if let Err(error) = self.write_turn_signal(session, &signal).await {
                crate::logging::warn(&format!("ACP turn state not written: {error:#}"));
            }
        }
    }
}
