// Purpose: Enumerate permitted onboarding transitions with costs and escape markers.
// Invariants: Allow reentry into a phase and require a declared edge for movement between different nodes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph/tests.rs
use super::{EdgeId, NodeId};

/// One directed transition.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    pub edge: EdgeId,
    /// In-TUI keystrokes to traverse this edge on the default path.
    pub keystrokes: u32,
    /// Whether this edge is an escape hatch (skip/defer/continue-degraded).
    /// Every non-terminal node needs at least one, so nobody is ever trapped.
    pub is_escape: bool,
}

/// The authored onboarding graph.
///
/// Compared to the version that previously lived only in the evaluator, this
/// adds the states the flow genuinely has but never modelled: a blocking
/// environment, a classified login failure, and a permanently rejected
/// credential. Those are exactly the states where users got stuck.
pub fn graph() -> Vec<Edge> {
    use EdgeId as E;
    use NodeId::*;
    vec![
        // ---- Entry routing, decided by probe + detected credentials ----
        Edge {
            from: Start,
            to: LoginOpenAi,
            edge: E::RouteFreshInstall,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: Start,
            to: LoginImport,
            edge: E::RouteImportable,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: Start,
            to: ModelSelect,
            edge: E::RouteAlreadyAuthed,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: Start,
            to: EnvBlocked,
            edge: E::RouteEnvBlocked,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: Start,
            to: CredRejected,
            edge: E::RouteCredRejected,
            keystrokes: 0,
            is_escape: false,
        },
        // ---- Environment is blocking: explain it, but never trap the user ----
        // Retry after fixing the reported problem (e.g. directory permissions).
        Edge {
            from: EnvBlocked,
            to: LoginOpenAi,
            edge: E::RetryOtherMethod,
            keystrokes: 1,
            is_escape: false,
        },
        // Or continue into a degraded session and deal with it later.
        Edge {
            from: EnvBlocked,
            to: Done,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Default provider sign-in ----
        Edge {
            from: LoginOpenAi,
            to: StartChoice,
            edge: E::ChooseSignIn,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginOpenAi,
            to: Done,
            edge: E::DeclineSignIn,
            keystrokes: 1,
            is_escape: true,
        },
        Edge {
            from: LoginOpenAi,
            to: LoginFailed,
            edge: E::LoginFail,
            keystrokes: 0,
            is_escape: false,
        },
        // ---- Import review ----
        Edge {
            from: LoginImport,
            to: StartChoice,
            edge: E::ImportAccepted,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginImport,
            to: LoginRecovery,
            edge: E::ImportEmpty,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginImport,
            to: Done,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Manual recovery: pick a provider yourself ----
        Edge {
            from: LoginRecovery,
            to: StartChoice,
            edge: E::LoginOk,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginRecovery,
            to: LoginFailed,
            edge: E::LoginFail,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: LoginRecovery,
            to: Done,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- A login failed: every exit here must be actionable ----
        // Try the method the environment probe says can actually work.
        Edge {
            from: LoginFailed,
            to: LoginRecovery,
            edge: E::RetryOtherMethod,
            keystrokes: 1,
            is_escape: false,
        },
        // Hand the diagnosis to an external agent (onboarding_repair.rs).
        Edge {
            from: LoginFailed,
            to: Done,
            edge: E::HandOffToAgent,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginFailed,
            to: Done,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Credential permanently rejected by the provider ----
        // Re-login mints a new token, which clears the terminal state.
        Edge {
            from: CredRejected,
            to: LoginRecovery,
            edge: E::RetryOtherMethod,
            keystrokes: 1,
            is_escape: false,
        },
        // Or proceed on whichever provider still works (degraded-ready).
        Edge {
            from: CredRejected,
            to: StartChoice,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Serverless runtime offer (once, after a model login) ----
        Edge {
            from: LoginOpenAi,
            to: Serverless,
            edge: E::OfferServerless,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginImport,
            to: Serverless,
            edge: E::OfferServerless,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: LoginRecovery,
            to: Serverless,
            edge: E::OfferServerless,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: Serverless,
            to: ModelSelect,
            edge: E::LoginOk,
            keystrokes: 2,
            is_escape: false,
        },
        Edge {
            from: Serverless,
            to: ModelSelect,
            edge: E::Skip,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Transient / legacy ----
        Edge {
            from: ModelSelect,
            to: StartChoice,
            edge: E::AutoAdvance,
            keystrokes: 0,
            is_escape: false,
        },
        Edge {
            from: ContinuePrompt,
            to: StartChoice,
            edge: E::ContinueYes,
            keystrokes: 1,
            is_escape: false,
        },
        Edge {
            from: ContinuePrompt,
            to: Suggestions,
            edge: E::ContinueNo,
            keystrokes: 1,
            is_escape: true,
        },
        // ---- Resting states ----
        Edge {
            from: StartChoice,
            to: Suggestions,
            edge: E::ChooseBlank,
            keystrokes: 1,
            is_escape: true,
        },
        Edge {
            from: StartChoice,
            to: Done,
            edge: E::ChooseReview,
            keystrokes: 1,
            is_escape: false,
        },
    ]
}

/// Whether the live flow just took a transition the graph actually declares.
///
/// A `false` here means the running code and the written-down graph disagree,
/// which is precisely the drift this module exists to catch. Callers log it
/// rather than panicking: a mismatch is a bug in our model, and crashing a
/// user's first run over a bookkeeping disagreement would be much worse than
/// the bug itself.
pub fn transition_is_declared(from: NodeId, to: NodeId) -> bool {
    // A phase can be re-entered with different inner data (e.g. the import
    // review advancing a candidate) without being a graph transition.
    from == to || graph().iter().any(|e| e.from == from && e.to == to)
}
