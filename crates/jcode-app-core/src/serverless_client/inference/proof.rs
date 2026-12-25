// Purpose: Prove that a failed gateway worker turn was refused before any work, from what the client's own provider did.
// Invariants: Without proof the outcome stays unknown. A cancelled call never settles and work is never forgotten within a turn.
use super::*;

/// What the local provider did for all inference calls of one gateway turn.
#[derive(Default)]
pub(super) struct TurnProof {
    unsettled: usize,
    acted: bool,
    /// The gateway named the turn's own request. An older one never does.
    root_named: bool,
    /// A request that was not named as the turn's own gave a complete answer.
    other_ended: bool,
    refusal: Option<anyhow::Error>,
}

impl TurnProof {
    fn refusal(&mut self, body: &str) -> Option<anyhow::Error> {
        // Without a named request the complete answer may be the turn's own.
        let maybe_answered = self.other_ended && !self.root_named;
        if self.unsettled > 0 || self.acted || maybe_answered {
            return None;
        }
        self.refusal
            .take_if(|error| body.contains(&format!("{error:#}")))
    }
}

/// One inference call. Dropped without [`Call::settle`], it proves nothing.
#[derive(Clone)]
pub(super) struct Call {
    proof: Arc<Mutex<TurnProof>>,
    /// The turn's own request, not one beside it (a summary that makes room).
    root: bool,
}

impl Call {
    pub fn start(turn: &Arc<Mutex<TurnProof>>, root: bool) -> Self {
        let call = Self {
            proof: turn.clone(),
            root,
        };
        let mut turn = call.turn();
        turn.unsettled += 1;
        turn.root_named |= root;
        drop(turn);
        call
    }

    fn turn(&self) -> std::sync::MutexGuard<'_, TurnProof> {
        self.proof.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The provider accepted the request.
    pub fn opened(&self, provider: &dyn Provider) {
        // Such an agent runs its tools without reporting them.
        if provider.owns_agent_loop() && !provider.relays_remote_agent_activity() {
            self.acted();
        }
    }

    pub fn acted(&self) {
        self.turn().acted = true;
    }

    /// `runs_tools`: the provider executes a tool as soon as it names it.
    pub fn saw(&self, event: &StreamEvent, runs_tools: bool) {
        match event {
            StreamEvent::Error {
                message,
                retry_after_secs,
            } => {
                let error =
                    jcode_agent_runtime::StreamError::new(message.clone(), *retry_after_secs);
                self.turn().refusal = Some(error.into());
            }
            // Beside the turn's own request a tool is not expected, so its name is enough.
            StreamEvent::ToolUseStart { .. } if runs_tools || !self.root => self.acted(),
            // The turn's own answer is complete, or its tools run next.
            StreamEvent::MessageEnd { .. } if self.root => self.acted(),
            StreamEvent::MessageEnd { .. } => self.turn().other_ended = true,
            StreamEvent::SoftInterruptRelayed { .. } => self.acted(),
            event if crate::network_retry::stream_event_commits_work(event) => self.acted(),
            _ => {}
        }
    }

    /// The call is over: `failure` is why, unless the stream reported it itself.
    pub fn settle(&self, failure: Option<anyhow::Error>) {
        let mut turn = self.turn();
        turn.unsettled -= 1;
        if failure.is_some() {
            turn.refusal = failure;
        }
    }
}

/// The local provider's own error, when it is why the gateway turn failed and
/// nothing ran before it. Such a turn may be sent again.
pub(in crate::serverless_client) fn harmless_refusal(
    binding: &str,
    session: &str,
    body: &str,
) -> Option<anyhow::Error> {
    let reason = body
        .trim()
        .strip_prefix("turn execution or persistence failed: ")?;
    let bindings = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    let active = bindings.get(binding).filter(|b| b.session == session)?;
    let mut turn = active.turn.lock().unwrap_or_else(|e| e.into_inner());
    turn.refusal(reason)
}
