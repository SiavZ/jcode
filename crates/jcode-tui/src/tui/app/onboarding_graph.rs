// Purpose: Define stable graph identities, node properties and the mapping from live phases.
// Invariants: Match every phase explicitly and keep labels independent of user input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/tests.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/tests.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// └── scripts/check_guardrails.sh
//! The onboarding state-space graph, as data.
//!
//! Onboarding is not one flow: it is a product of independent state spaces (UI
//! phase x per-provider credential state x environment capability x import
//! candidates). Historically only the UI phase was explicit, so cross-axis bugs
//! were found one at a time in production. This module writes the whole graph
//! down so it can be checked exhaustively instead of reviewed by eye.
//!
//! Three things live here:
//!
//!   1. [`NodeId`] / [`EdgeId`] / [`FailureReason`]: the closed vocabulary. These
//!      are the only strings that ever reach telemetry, which is what makes the
//!      trace payload structurally incapable of carrying user data.
//!   2. [`graph`]: the authored nodes and edges, including the failure and
//!      recovery nodes that the flow really has but never modelled.
//!   3. [`check_invariants`]: the properties every future edit must preserve
//!      (no dead ends, every failure recovers, bounded work, escape hatches).
//!
//! The graph is deliberately *descriptive*: the live `App` state machine remains
//! the implementation, and `onboarding_eval.rs` drives the real app across
//! authored edges to prove the description stays faithful. That gives the
//! anti-drift guarantee without a risky rewrite of the running flow.

// Most of this descriptive graph is exercised by the exhaustive tests below.
// The live flow only needs the node vocabulary, so production builds naturally
// leave the invariant-checking helpers unused.
#![cfg_attr(not(test), allow(dead_code))]
mod invariants;
mod transitions;
#[cfg(test)]
pub use invariants::*;
pub use transitions::*;

/// A node in the onboarding graph.
///
/// Wildcard-free everywhere it is matched, so adding a variant fails to compile
/// until it has been classified, scored, and given outgoing edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NodeId {
    /// Virtual entry. Routing out of here is decided by probed environment and
    /// detected credentials, not by a keystroke.
    Start,
    /// Environment probe says a login cannot possibly be saved or completed.
    /// Modelled explicitly so the user is told *before* burning a login attempt.
    EnvBlocked,
    /// Fresh install, nothing to import: offer the default provider sign-in.
    LoginOpenAi,
    /// Detected external CLI logins, shown as a checkbox review.
    LoginImport,
    /// Nothing importable and the default sign-in was declined or failed.
    LoginRecovery,
    /// A login attempt failed. Distinct from `LoginRecovery` because we know the
    /// classified reason here and can offer a targeted next method.
    LoginFailed,
    /// Credentials exist but the provider rejected them permanently. Terminal
    /// for the credential, not for the user: they can re-login or continue on a
    /// different provider.
    CredRejected,
    /// Offer the serverless runtime and create a Jcode account.
    Serverless,
    /// Legacy transient phase, auto-advances.
    ModelSelect,
    /// "Continue where you left off?" (legacy/replay path).
    ContinuePrompt,
    /// Action picker: suggested review, or a blank session.
    StartChoice,
    /// Prompt suggestion cards; the resting state.
    Suggestions,
    /// Onboarding is over and the normal UI has taken over.
    Done,
}

impl NodeId {
    /// Closed-vocabulary label. Safe to send in telemetry verbatim.
    pub fn label(self) -> &'static str {
        match self {
            NodeId::Start => "start",
            NodeId::EnvBlocked => "env_blocked",
            NodeId::LoginOpenAi => "login_openai",
            NodeId::LoginImport => "login_import",
            NodeId::LoginRecovery => "login_recovery",
            NodeId::LoginFailed => "login_failed",
            NodeId::CredRejected => "cred_rejected",
            NodeId::Serverless => "serverless",
            NodeId::ModelSelect => "model_select",
            NodeId::ContinuePrompt => "continue_prompt",
            NodeId::StartChoice => "start_choice",
            NodeId::Suggestions => "suggestions",
            NodeId::Done => "done",
        }
    }

    /// Every node. The invariant checks iterate this, so a new variant is
    /// automatically covered once added here (and the compiler forces that via
    /// the wildcard-free `label`/`props` matches).
    pub fn all() -> [NodeId; 13] {
        [
            NodeId::Start,
            NodeId::EnvBlocked,
            NodeId::LoginOpenAi,
            NodeId::LoginImport,
            NodeId::LoginRecovery,
            NodeId::LoginFailed,
            NodeId::CredRejected,
            NodeId::Serverless,
            NodeId::ModelSelect,
            NodeId::ContinuePrompt,
            NodeId::StartChoice,
            NodeId::Suggestions,
            NodeId::Done,
        ]
    }
}

/// Why a traversal left a node. Closed vocabulary; telemetry-safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeId {
    /// Probe found a blocking environment problem.
    RouteEnvBlocked,
    /// Probe found no importable logins: offer the default sign-in.
    RouteFreshInstall,
    /// Probe detected external CLI logins worth importing.
    RouteImportable,
    /// Probe found working credentials already.
    RouteAlreadyAuthed,
    /// Probe found a credential the provider permanently rejected.
    RouteCredRejected,
    /// User picked the default provider sign-in.
    ChooseSignIn,
    /// User declined the sign-in and deferred to `/login`.
    DeclineSignIn,
    /// Import review committed (any number of candidates).
    ImportAccepted,
    /// Import produced nothing usable.
    ImportEmpty,
    /// A login completed and validated.
    LoginOk,
    /// A login attempt failed.
    LoginFail,
    /// User retried with a different method after a failure.
    RetryOtherMethod,
    /// User handed the problem to an external coding agent (`onboarding_repair`).
    HandOffToAgent,
    /// User skipped ahead, accepting a degraded state.
    Skip,
    /// A login finished and the one-time serverless offer has not been answered.
    OfferServerless,
    /// Auto-advance with no user input.
    AutoAdvance,
    /// User chose the suggested review action.
    ChooseReview,
    /// User chose a blank new session.
    ChooseBlank,
    /// User answered the resume prompt affirmatively.
    ContinueYes,
    /// User declined to resume.
    ContinueNo,
}

impl EdgeId {
    /// Closed-vocabulary label. Safe to send in telemetry verbatim.
    pub fn label(self) -> &'static str {
        match self {
            EdgeId::RouteEnvBlocked => "route_env_blocked",
            EdgeId::RouteFreshInstall => "route_fresh_install",
            EdgeId::RouteImportable => "route_importable",
            EdgeId::RouteAlreadyAuthed => "route_already_authed",
            EdgeId::RouteCredRejected => "route_cred_rejected",
            EdgeId::ChooseSignIn => "choose_sign_in",
            EdgeId::DeclineSignIn => "decline_sign_in",
            EdgeId::ImportAccepted => "import_accepted",
            EdgeId::ImportEmpty => "import_empty",
            EdgeId::LoginOk => "login_ok",
            EdgeId::LoginFail => "login_fail",
            EdgeId::RetryOtherMethod => "retry_other_method",
            EdgeId::HandOffToAgent => "hand_off_to_agent",
            EdgeId::Skip => "skip",
            EdgeId::OfferServerless => "offer_serverless",
            EdgeId::AutoAdvance => "auto_advance",
            EdgeId::ChooseReview => "choose_review",
            EdgeId::ChooseBlank => "choose_blank",
            EdgeId::ContinueYes => "continue_yes",
            EdgeId::ContinueNo => "continue_no",
        }
    }
}

/// Structural properties of a node, used by the invariant checks and the
/// efficiency scorecard.
#[derive(Clone, Copy, Debug)]
pub struct NodeProps {
    /// The user must make a choice here.
    pub is_decision: bool,
    /// A timeout/auto default exists, so the user is not forced to answer.
    pub has_default: bool,
    /// Reaching this node means the user can type a real prompt.
    pub is_ready: bool,
    /// No further onboarding transitions leave this node.
    pub is_terminal: bool,
    /// This node represents something having gone wrong. Failure nodes are held
    /// to a stricter standard: they must have a recovery edge that is not
    /// "restart jcode".
    pub is_failure: bool,
    /// The user never rests here: it auto-advances before a frame is drawn.
    /// Transient nodes are exempt from the escape-hatch rule because there is
    /// nothing to escape from, but they still must make progress.
    pub is_transient: bool,
    /// Retained only for replay/test fixtures; the live flow never enters it.
    /// Exempt from reachability so the checker does not force us to invent a
    /// fake entry edge, but flagged here so it is obvious this is dead weight
    /// that should eventually be deleted.
    pub is_legacy: bool,
}

/// Per-node properties. Wildcard-free: a new node must be classified here.
pub fn node_props(node: NodeId) -> NodeProps {
    use NodeId::*;
    match node {
        Start => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        // Blocking environment problem (e.g. unwritable config dir). A failure,
        // but a recoverable one: the user can skip into a degraded session.
        EnvBlocked => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: true,
            is_transient: false,
            is_legacy: false,
        },
        LoginOpenAi => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        LoginImport => NodeProps {
            is_decision: true,
            has_default: true,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        LoginRecovery => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        LoginFailed => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: true,
            is_transient: false,
            is_legacy: false,
        },
        CredRejected => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: true,
            is_transient: false,
            is_legacy: false,
        },
        // Optional: defaults to the first email, Esc/Skip keeps sessions local.
        Serverless => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        // Auto-advances before a frame is drawn, so the user never sits here.
        ModelSelect => NodeProps {
            is_decision: false,
            has_default: true,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: true,
            is_legacy: false,
        },
        // Legacy: retained for replay/test fixtures. The live flow no longer
        // enters it (see the OnboardingPhase::ContinuePrompt doc comment).
        ContinuePrompt => NodeProps {
            is_decision: true,
            has_default: true,
            is_ready: false,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: true,
        },
        StartChoice => NodeProps {
            is_decision: true,
            has_default: false,
            is_ready: true,
            is_terminal: false,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        Suggestions => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: true,
            is_terminal: true,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
        Done => NodeProps {
            is_decision: false,
            has_default: false,
            is_ready: false,
            is_terminal: true,
            is_failure: false,
            is_transient: false,
            is_legacy: false,
        },
    }
}

/// Map a live [`OnboardingPhase`] onto its graph node.
///
/// This is what connects the description to the implementation: the running
/// flow reports its transitions in graph terms, so a debug log (and, later, a
/// telemetry trace) describes a path we can replay and check. Wildcard-free, so
/// a new phase variant fails to compile until it has a node.
pub fn node_for_phase(phase: &super::onboarding_flow::OnboardingPhase) -> NodeId {
    use super::onboarding_flow::OnboardingPhase as P;
    match phase {
        P::Login { import: Some(_) } => NodeId::LoginImport,
        P::Login { import: None } => NodeId::LoginRecovery,
        P::LoginOpenAi { .. } => NodeId::LoginOpenAi,
        P::Serverless { .. } => NodeId::Serverless,
        P::ModelSelect => NodeId::ModelSelect,
        P::ContinuePrompt { .. } => NodeId::ContinuePrompt,
        P::StartChoice { .. } => NodeId::StartChoice,
        P::Suggestions => NodeId::Suggestions,
        P::Done => NodeId::Done,
    }
}

#[cfg(test)]
mod tests;
