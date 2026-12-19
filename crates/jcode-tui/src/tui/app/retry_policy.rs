// Purpose: Hold the retry, overload, completion-gate and undo limits and clear a pending retry or fallback offer.
// Invariants: Retries stay bounded by these limits, and clearing a retry drops the saved draft together with its rate-limit hold.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── external: std [runtime]
use super::*;

impl App {
    pub(super) const AUTO_RETRY_BASE_DELAY_SECS: u64 = 2;
    pub(super) const AUTO_RETRY_MAX_ATTEMPTS: u8 = 3;
    /// Turn-level resends after a provider overload (5xx / 529). The stream
    /// layer already retried several times within seconds, so these waits are
    /// longer: about 3.5 minutes in total before giving up.
    pub(super) const OVERLOAD_RETRY_MAX_ATTEMPTS: u8 = 4;
    pub(super) const OVERLOAD_RETRY_DELAYS_SECS: [u64; 4] = [15, 30, 60, 120];
    /// Hidden reminder sent instead of a full resend when a provider failure
    /// hits a turn that already streamed output or ran tools. The server saved
    /// every completed step, so the model can pick up from there.
    pub(super) const PROVIDER_ERROR_CONTINUATION: &str = "[The model provider failed mid-turn with a temporary error. Everything up to your last completed tool result is saved; the reply you were writing when it failed was lost. Continue the task from where you left off.]";
    /// Budget for completion-confidence gate nudges per auto-poke cycle.
    /// Observed live: a session that stopped updating its todos was re-nudged
    /// with the same hidden continuation every ~5 seconds indefinitely, one
    /// full API call per nudge. The counter resets whenever a nudge actually
    /// changes the stored todos (progress) or auto-poke is re-armed.
    pub(super) const TODO_COMPLETION_GATE_MAX_ATTEMPTS: u8 = 5;
    /// Consecutive guardrail/refusal-stopped turns tolerated before automatic
    /// continuation paths (auto-poke, overnight poke) are stopped. Guardrail
    /// refusals are deterministic for the same request, so re-poking the same
    /// session just burns one refused API call per poke forever (observed
    /// live: refusal + auto-poke alternating every ~7s until interrupted).
    pub(super) const GUARDRAIL_STOP_MAX_CONSECUTIVE: u8 = 2;
    /// Circuit breaker for credential failures: once this many consecutive
    /// turn errors classify as credential/auth failures, every automatic
    /// resend path (auto-retry, auto-poke, overnight poke, queued follow-ups)
    /// is stopped until auth changes or a turn succeeds. Telemetry showed
    /// runaway sessions logging thousands of 401s at one failed turn per
    /// retry (18k in one session) because retry loops kept resending against
    /// a dead credential.
    pub(super) const CREDENTIAL_FAILURE_BREAKER_THRESHOLD: u32 = 3;
    pub(super) const INPUT_UNDO_LIMIT: usize = 128;
    pub(super) const CLIENT_FOCUS_RECORD_DEBOUNCE: Duration = Duration::from_secs(2);

    pub(super) fn clear_pending_remote_retry(&mut self) {
        self.last_submitted_draft = None;
        self.rate_limit_pending_message = None;
        self.rate_limit_reset = None;
    }

    pub(super) fn clear_pending_fallback_offer(&mut self) {
        self.pending_fallback_offer = None;
        self.pending_fallback_resend = None;
    }
}
