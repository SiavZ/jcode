// Purpose: Prove that a failed gateway worker turn was refused before any work, from what the client's own provider did.
// Invariants: Without proof the outcome stays unknown. A cancelled call never settles and work is never forgotten within a turn.
use super::*;

/// What the local provider did for all inference calls of one gateway turn.
#[derive(Default)]
pub(super) struct TurnProof {
    unsettled: usize,
    acted: bool,
    refusal: Option<anyhow::Error>,
}

impl TurnProof {
    fn refusal(&mut self, body: &str) -> Option<anyhow::Error> {
        if self.unsettled > 0 || self.acted {
            return None;
        }
        self.refusal
            .take_if(|error| body.contains(&format!("{error:#}")))
    }
}

/// One inference call. Dropped without [`Call::settle`], it proves nothing.
#[derive(Clone)]
pub(super) struct Call(Arc<Mutex<TurnProof>>);

impl Call {
    pub fn start(turn: &Arc<Mutex<TurnProof>>) -> Self {
        let call = Self(turn.clone());
        call.turn().unsettled += 1;
        call
    }

    fn turn(&self) -> std::sync::MutexGuard<'_, TurnProof> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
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
            StreamEvent::ToolUseStart { .. } if runs_tools => self.acted(),
            StreamEvent::MessageEnd { .. } | StreamEvent::SoftInterruptRelayed { .. } => {
                self.acted()
            }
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
