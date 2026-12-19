// Purpose: Define the subscribe nudge trigger and per-session state that App stores as a field.
// Invariants: Holds data only; trigger rules and the weekly cooldown stay in subscribe_nudge.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/subscribe_nudge/state.rs
// └── external: std [runtime]
/// Why a nudge fired. Used to build the message and recorded in the state file
/// so we can tune trigger mix later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui::app) enum SubscribeNudgeTrigger {
    /// The provider rate-limited the user mid-turn.
    RateLimited,
    /// A 1h+ todo group completed with all items passing the quality gate.
    LongTaskCompleted,
    /// An in-flight turn was interrupted by a network drop or laptop sleep.
    TurnInterrupted,
    /// A local `cargo` build/test/check took a long time or ran out of memory.
    SlowRustBuild,
}

/// Per-session state for the subscribe nudge.
#[derive(Default)]
pub(in crate::tui::app) struct SubscribeNudgeState {
    /// Whether the nudge already fired this session.
    pub(super) shown_this_session: bool,
    /// Last trigger that fired in this session, used to tailor `/subscribe`.
    pub(super) last_trigger: Option<SubscribeNudgeTrigger>,
    /// When this session's todo list first showed incomplete work, for the
    /// 1h+ long-task nudge.
    pub(super) todo_started: Option<std::time::Instant>,
}
