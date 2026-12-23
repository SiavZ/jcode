// Purpose: Track current generation, turn and tool state for attachment updates and release oversized event buffers.
// Invariants: Ignore stale generations and prevent late events from overwriting the active turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/connection_metadata.rs
// └── crates/jcode-protocol/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/connection_metadata.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_metadata_tests.rs
//! Connection metadata transitions and retained event-buffer cleanup.

use super::*;

#[derive(Default)]
pub(super) struct ConnectionMetadata {
    generation: String,
    turn: Option<crate::protocol::TurnIdentity>,
    tool_id: Option<String>,
    ended: bool,
}

pub(super) fn release_large_event_buffer(buffer: &mut Vec<u8>) {
    // Keep ordinary streaming allocations, but do not pin a large History or
    // tool-result payload for the rest of a long-lived connection.
    if buffer.capacity() > 64 * 1024 {
        *buffer = Vec::new();
    }
}

impl ConnectionMetadata {
    pub(super) fn relevant(event: &ServerEvent) -> bool {
        match event {
            ServerEvent::TurnEvent { event, .. } => matches!(
                event.as_ref(),
                ServerEvent::ToolStart { .. }
                    | ServerEvent::ToolDone { .. }
                    | ServerEvent::Done { .. }
                    | ServerEvent::Error { .. }
                    | ServerEvent::Interrupted
            ),
            ServerEvent::TurnStarted { .. }
            | ServerEvent::TurnState { .. }
            | ServerEvent::ToolStart { .. }
            | ServerEvent::ToolDone { .. } => true,
            _ => false,
        }
    }

    pub(super) fn observe_attached<'a>(
        &mut self,
        event: &'a ServerEvent,
        generation: &str,
    ) -> Option<(bool, Option<&'a str>)> {
        // History bypasses the forwarder. Bind to the actual attachment before
        // adopting a mid-turn event, ignoring queued events from the old runtime.
        let source = match event {
            ServerEvent::TurnStarted { identity } | ServerEvent::TurnEvent { identity, .. } => {
                &identity.runtime_generation
            }
            ServerEvent::TurnState {
                runtime_generation, ..
            } => runtime_generation,
            _ => generation,
        };
        if source != generation {
            return None;
        }
        if self.generation != generation {
            *self = Self {
                generation: generation.to_owned(),
                ..Self::default()
            };
        }
        self.observe(event)
    }

    // The forwarder sees scoped events even for legacy clients. Bare Done/Error
    // are request replies, and their request IDs are unrelated to turn IDs.
    pub(super) fn observe<'a>(
        &mut self,
        event: &'a ServerEvent,
    ) -> Option<(bool, Option<&'a str>)> {
        let observed = match event {
            ServerEvent::TurnStarted { identity } => {
                self.turn = Some(identity.clone());
                self.ended = false;
                self.tool_id = None;
                return Some((true, None));
            }
            ServerEvent::TurnState {
                runtime_generation,
                turn_id,
                ..
            } => {
                let turn = turn_id.map(|turn_id| crate::protocol::TurnIdentity {
                    runtime_generation: runtime_generation.clone(),
                    turn_id,
                });
                if self.turn == turn && self.turn.is_some() {
                    return None;
                }
                self.turn = turn;
                self.ended = self.turn.is_none();
                self.tool_id = None;
                return Some((self.turn.is_some(), None));
            }
            ServerEvent::TurnEvent {
                identity, event, ..
            } if !self.ended && self.turn.as_ref().is_none_or(|active| active == identity) => {
                // A mid-turn attachment gets History directly on the writer and
                // can miss TurnStarted. Its first scoped event supplies the ID.
                if self.turn.is_none() {
                    if self.tool_id.is_some()
                        || matches!(event.as_ref(), ServerEvent::TurnEvent { .. })
                    {
                        return None;
                    }
                    self.turn = Some(identity.clone());
                }
                event.as_ref()
            }
            // Manual subagent calls have a tool ID but no enclosing turn.
            ServerEvent::ToolStart { .. } | ServerEvent::ToolDone { .. } if self.turn.is_none() => {
                event
            }
            _ => return None,
        };
        match observed {
            ServerEvent::ToolStart { id, name } => {
                self.tool_id = Some(id.clone());
                Some((true, Some(name)))
            }
            ServerEvent::ToolDone { id, .. } if self.tool_id.as_ref() == Some(id) => {
                self.tool_id = None;
                Some((self.turn.is_some(), None))
            }
            ServerEvent::Done { .. } | ServerEvent::Error { .. } | ServerEvent::Interrupted => {
                self.turn = None;
                self.ended = true;
                self.tool_id = None;
                Some((false, None))
            }
            _ => None,
        }
    }
}
