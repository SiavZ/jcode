// Purpose: Define ordered quality, confidence, delivery and verification states with wire labels and telemetry scores.
// Invariants: Serialize canonical snake case, keep legacy aliases read-only and preserve the declared level order.
// Outbound module/file tree:
// crates/jcode-task-types/src/assessment.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-task-types/src/assessment.rs
// ├── crates/jcode-task-types/src/lib.rs
// └── crates/jcode-task-types/src/todo.rs
use serde::{Deserialize, Serialize};

/// Declare a semantic assessment enum that serializes and deserializes as a
/// snake_case string.
macro_rules! semantic_state {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $variant:ident = $label:literal $(| $legacy:literal)*, score: $score:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $( $variant, )+
        }

        impl $name {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $( Self::$variant => $label, )+
                }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value.trim().to_ascii_lowercase().as_str() {
                    $( $label => Some(Self::$variant), )+
                    _ => None,
                }
            }

            /// Representative 0-100 score for telemetry aggregation.
            pub fn telemetry_score(&self) -> u8 {
                match self {
                    $( Self::$variant => $score, )+
                }
            }

            /// How many ordered levels separate two states.
            pub fn level(&self) -> u8 {
                *self as u8
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                use serde::de::Error;
                let raw = String::deserialize(deserializer)?;
                match raw.trim().to_ascii_lowercase().as_str() {
                    $( $( $legacy => return Ok(Self::$variant), )* )+
                    _ => {}
                }
                Self::parse(&raw).ok_or_else(|| {
                    D::Error::custom(format!(
                        concat!("invalid ", stringify!($name), " state: {}"),
                        raw
                    ))
                })
            }
        }
    };
}

semantic_state! {
    /// How well the agent understands what the user actually wants.
    IntentUnderstanding {
        Uncertain = "uncertain", score: 40,
        Partial = "partial", score: 80,
        Clear = "clear", score: 100,
    }
}

semantic_state! {
    /// Whether an iterative goal has a defensible reason to stop. Unlike
    /// feedback-loop quality, this records how far that loop has actually been
    /// exercised rather than whether progress can be measured in principle.
    IterationMaturity {
        NotStarted = "not_started", score: 6,
        Exploring = "exploring", score: 21,
        Improving = "improving", score: 40,
        PlateauUnproven = "plateau_unproven", score: 60,
        OutcomeReached = "outcome_reached", score: 74,
        ConstraintsExhausted = "constraints_exhausted", score: 84,
        PlateauConfirmed = "plateau_confirmed", score: 92,
        BudgetExhausted = "budget_exhausted", score: 98,
    }
}

impl IterationMaturity {
    /// Terminal bases that can justify completing a goal. `BudgetExhausted` is
    /// deliberately terminal but not "better" than a confirmed plateau.
    pub fn permits_completion(self) -> bool {
        matches!(
            self,
            Self::OutcomeReached
                | Self::ConstraintsExhausted
                | Self::PlateauConfirmed
                | Self::BudgetExhausted
        )
    }
}

semantic_state! {
    /// How much of a goal's correctness its feedback loop can report on its
    /// own, without the agent's or the user's judgment.
    FeedbackLoopState {
        Absent = "absent", score: 10,
        Weak = "weak", score: 35,
        Usable = "usable", score: 65,
        Strong = "strong", score: 88,
        Closed = "closed", score: 98,
    }
}

semantic_state! {
    /// How directly a goal's feedback loop represents the behavior or outcome
    /// the user will actually accept.
    FeedbackLoopRelevance {
        Indirect = "indirect", score: 12,
        Synthetic = "synthetic", score: 37,
        Representative = "representative", score: 75,
        AcceptanceBlocked = "acceptance_blocked", score: 88,
        AcceptanceAligned = "acceptance_aligned", score: 98,
    }
}

semantic_state! {
    /// How broadly a goal's feedback loop exercises the paths on which the
    /// result can succeed or fail.
    FeedbackLoopCoverage {
        Narrow = "narrow", score: 25,
        MainPaths = "main_paths", score: 75,
        EdgeAndIntegrationPaths = "edge_and_integration_paths", score: 98,
    }
}

semantic_state! {
    /// How completely a goal's explicit requirements and changed public outputs
    /// are connected to concrete checks and observed results.
    FeedbackLoopTraceability {
        Unmapped = "unmapped", score: 25,
        Partial = "partial", score: 75,
        Complete = "complete", score: 98,
    }
}

semantic_state! {
    /// Evidence state behind a todo: from an unexamined guess to a result
    /// verified end to end.
    ConfidenceState {
        Speculative = "speculative", score: 40,
        Plausible = "plausible", score: 80,
        Validated = "validated", score: 96,
        Verified = "verified", score: 100,
    }
}

impl ConfidenceState {
    pub fn from_level(level: u8) -> Self {
        match level {
            0 => Self::Speculative,
            1 => Self::Plausible,
            2 => Self::Validated,
            _ => Self::Verified,
        }
    }
}

semantic_state! {
    /// Intrinsic difficulty of a goal. Descriptive, never gated: it only
    /// calibrates how much delivery follow-through a completion review expects.
    Difficulty {
        Trivial = "trivial", score: 6,
        Routine = "routine", score: 19,
        Involved = "involved", score: 32,
        Complex = "complex", score: 45,
        Hard = "hard", score: 58,
        Expert = "expert", score: 71,
        Research = "research", score: 84,
        OpenEnded = "open_ended", score: 95,
    }
}

semantic_state! {
    /// How far beyond the literal request the agent's work extended.
    /// Descriptive, never gated.
    Autonomy {
        RequestedOnly = "requested_only", score: 12,
        NecessaryFollowthrough = "necessary_followthrough", score: 38,
        Proactive = "proactive", score: 62,
        Stewardship = "stewardship", score: 88,
    }
}

semantic_state! {
    /// How far a goal's result actually traveled toward the user's outcome.
    DeliveryState {
        Undelivered = "undelivered" | "not_started" | "change_made" | "integrated" | "workflow_validated", score: 0,
        PartiallyDelivered = "partially_delivered", score: 50,
        Delivered = "delivered" | "outcome_delivered", score: 98,
    }
}

semantic_state! {
    /// How the result was checked, independent of whether it reached the user.
    VerificationState {
        Unchecked = "unchecked", score: 0,
        CheckedInIsolation = "checked_in_isolation", score: 50,
        CheckedEndToEnd = "checked_end_to_end", score: 98,
    }
}
