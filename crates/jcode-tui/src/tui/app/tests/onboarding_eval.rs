// Purpose: Classify onboarding phases and score authored entry paths for the offline evaluator.
// Invariants: Match every phase exhaustively and share the same scoring functions with signal liveness tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/calibration.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval_helpers_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/calibration.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval_helpers_01.rs
// Offline onboarding-efficiency evaluator.
//
// We cannot (and do not want to) collect data from real users, so instead of
// measuring a live funnel we treat the onboarding flow as an artifact and score
// the artifact. The evaluator drives the REAL `App` state machine and renders
// the REAL onboarding screens, so its numbers describe production, not a mock.
//
// Four tiers (see the team discussion):
//
//   Tier 0  meta / coverage  - how much of the flow we actually score, and a
//                              fidelity guard so the evaluator can't silently
//                              drift from the real state machine.
//   Tier 1  static flow      - structural counts over the flow graph: in-TUI
//                              keystrokes, decision points, screens-to-ready,
//                              dead-ends. Pure counting, no judgment.
//   Tier 3  screen quality   - per-screen rubric scored from the REAL rendered
//                              copy: reading load, key-hint consistency, an
//                              escape hatch (skip/anytime/optional).
//
//   (Tier 2 - simulated journeys - is folded into Tier 1 here: we drive the
//    real app to validate every authored edge, so the "static" table is itself
//    simulation-checked.)
//
// Run the human-readable scorecard with:
//   cargo test -p jcode-tui onboarding_eval_scorecard -- --nocapture
//
// NOTE: `include!`d into `crate::tui::app::tests`, which already imports the
// onboarding types and the `render_onboarding_text` / `create_test_app` test
// helpers (from onboarding_flow.rs / onboarding_golden.rs / support_failover).
// Reference shared items directly; do not re-import to avoid duplicate-import
// errors.

// ---------------------------------------------------------------------------
// Tier 0: screen coverage via an exhaustive, wildcard-free classifier.
//
// Every `OnboardingPhase` variant MUST be named here. There is intentionally no
// `_ =>` arm: adding a new phase to the enum will fail to compile until someone
// classifies (and therefore scores) it. That is the anti-drift guarantee.
// ---------------------------------------------------------------------------

/// How a phase surfaces to the user, for scoring purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenSurface {
    /// Rendered by the onboarding welcome body (`draw_onboarding_welcome`).
    WelcomeBody,
    /// Rendered as the action-only onboarding picker overlay.
    PickerOverlay,
    /// Transient/auto-advancing: never rests in front of the user.
    Transient,
    /// Terminal: onboarding is over, the normal UI takes over.
    Terminal,
}

fn classify_phase_surface(phase: &OnboardingPhase) -> ScreenSurface {
    match phase {
        OnboardingPhase::Login { .. } => ScreenSurface::WelcomeBody,
        OnboardingPhase::LoginOpenAi { .. } => ScreenSurface::WelcomeBody,
        OnboardingPhase::ContinuePrompt { .. } => ScreenSurface::WelcomeBody,
        OnboardingPhase::Serverless { .. } => ScreenSurface::WelcomeBody,
        OnboardingPhase::Suggestions => ScreenSurface::WelcomeBody,
        OnboardingPhase::StartChoice { .. } => ScreenSurface::PickerOverlay,
        // ModelSelect immediately auto-advances; it never rests on screen.
        OnboardingPhase::ModelSelect => ScreenSurface::Transient,
        OnboardingPhase::Done => ScreenSurface::Terminal,
    }
}

/// Every `OnboardingPhase` variant, used to assert screen coverage. Kept in
/// sync with the enum by the same wildcard-free discipline as the classifier.
fn all_onboarding_phases() -> Vec<(&'static str, OnboardingPhase)> {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;
    let now = std::time::Instant::now();
    let review = ImportReview::new(vec![
        ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
        ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
    ])
    .unwrap();
    vec![
        (
            "Login{import}",
            OnboardingPhase::Login {
                import: Some(review),
            },
        ),
        ("Login{recovery}", OnboardingPhase::Login { import: None }),
        (
            "LoginOpenAi",
            OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            },
        ),
        (
            "Serverless",
            OnboardingPhase::Serverless {
                page: crate::tui::app::onboarding_serverless::ServerlessPage::new(
                    None,
                    vec![("you@example.com".into(), "Codex".into())],
                ),
            },
        ),
        ("ModelSelect", OnboardingPhase::ModelSelect),
        (
            "ContinuePrompt",
            OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: now,
            },
        ),
        (
            "StartChoice",
            OnboardingPhase::StartChoice { shown_at: now },
        ),
        ("Suggestions", OnboardingPhase::Suggestions),
        ("Done", OnboardingPhase::Done),
    ]
}

// ---------------------------------------------------------------------------
// Tier 1: static flow graph. Each entry path is authored as data, then the
// counts are derived. Selected edges are independently driven through the REAL
// app in the fidelity tests below, so the table cannot silently diverge.
// ---------------------------------------------------------------------------

/// One screen the user must clear on an entry path.
struct Step {
    /// Phase label (for the report / cross-referencing the phase table).
    #[allow(dead_code)]
    phase: &'static str,
    /// In-TUI keystrokes to advance on the happy (default) path.
    keystrokes: u32,
    /// Whether this screen forces a yes/no or pick decision.
    is_decision: bool,
    /// Whether advancing crosses an external boundary (e.g. browser OAuth) that
    /// is outside our keystroke budget but is still real user effort/time.
    external_boundary: bool,
}

struct Path {
    name: &'static str,
    /// How common we expect this path to be for brand-new users (weight for the
    /// composite). Does not need to be precise; it just stops a rare recovery
    /// path from dominating the headline number.
    weight: f64,
    steps: Vec<Step>,
    /// Does the happy path end with the user able to type a real prompt with a
    /// working login? (Decline paths reach a resting screen but still need a
    /// login, so they are "settled" but not "ready".)
    reaches_ready: bool,
}

fn entry_paths() -> Vec<Path> {
    vec![
        Path {
            name: "Fresh install, no detected logins (accept OpenAI)",
            weight: 0.40,
            reaches_ready: true,
            steps: vec![
                Step {
                    phase: "LoginOpenAi",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: true,
                },
                Step {
                    phase: "StartChoice",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
            ],
        },
        Path {
            name: "Fresh install, decline login (defer to /login)",
            weight: 0.10,
            reaches_ready: false,
            steps: vec![
                Step {
                    phase: "LoginOpenAi",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
                Step {
                    phase: "Done",
                    keystrokes: 0,
                    is_decision: false,
                    external_boundary: false,
                },
            ],
        },
        Path {
            name: "Fresh install, import 1 detected login",
            weight: 0.20,
            reaches_ready: true,
            steps: vec![
                Step {
                    phase: "Login{import}",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
                Step {
                    phase: "StartChoice",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
            ],
        },
        Path {
            name: "Fresh install, import 2 detected logins",
            weight: 0.10,
            reaches_ready: true,
            steps: vec![
                // Single-screen checkbox list, all pre-checked: one Enter imports
                // every detected login at once (no per-candidate page).
                Step {
                    phase: "Login{import}",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
                Step {
                    phase: "StartChoice",
                    keystrokes: 1,
                    is_decision: true,
                    external_boundary: false,
                },
            ],
        },
        Path {
            name: "Already authenticated at startup",
            weight: 0.20,
            reaches_ready: true,
            steps: vec![Step {
                phase: "StartChoice",
                keystrokes: 1,
                is_decision: true,
                external_boundary: false,
            }],
        },
    ]
}

struct PathMetrics {
    keystrokes: u32,
    decisions: u32,
    screens: u32,
    external_boundaries: u32,
    reaches_ready: bool,
}

fn path_metrics(path: &Path) -> PathMetrics {
    PathMetrics {
        keystrokes: path.steps.iter().map(|s| s.keystrokes).sum(),
        decisions: path.steps.iter().filter(|s| s.is_decision).count() as u32,
        screens: path.steps.len() as u32,
        external_boundaries: path.steps.iter().filter(|s| s.external_boundary).count() as u32,
        reaches_ready: path.reaches_ready,
    }
}

/// Tier 1 score for a path, 0..=100. Penalize keystrokes, decisions, and extra
/// screens; reward reaching a ready state. The weights are deliberately simple
/// and transparent so the number is explainable.
fn tier1_path_score(m: &PathMetrics) -> f64 {
    tier1_path_score_w(m, &Tier1Weights::default())
}

/// Tunable Tier 1 weights, factored out so the meta-evaluation layer can
/// perturb them for sensitivity analysis. The `default()` values are the ones
/// used by the live scorecard.
#[derive(Clone, Copy)]
struct Tier1Weights {
    per_keystroke: f64,
    per_decision: f64,
    per_extra_screen: f64,
    not_ready: f64,
}

impl Default for Tier1Weights {
    fn default() -> Self {
        Self {
            per_keystroke: 6.0,
            per_decision: 8.0,
            per_extra_screen: 5.0,
            not_ready: 20.0,
        }
    }
}

fn tier1_path_score_w(m: &PathMetrics, w: &Tier1Weights) -> f64 {
    let mut score = 100.0;
    score -= (m.keystrokes as f64) * w.per_keystroke;
    score -= (m.decisions as f64) * w.per_decision;
    score -= (m.screens.saturating_sub(1) as f64) * w.per_extra_screen;
    if !m.reaches_ready {
        score -= w.not_ready;
    }
    score.clamp(0.0, 100.0)
}

// ===========================================================================
// Tier M: meta-evaluation. Validates the SCORING SYSTEM itself (not the
// onboarding flow) along five properties:
//
//   1. Monotonicity   - making a flow/screen strictly worse never raises its
//                        score (and better never lowers it). Guards sign errors
//                        and direction.
//   2. Anchoring      - hand-built known-good / known-bad reference artifacts
//                        land in the right score bands. Gives the 0-100 scale
//                        meaning.
//   3. Discrimination - the good vs bad anchors are separated by a wide margin,
//                        so the metric actually distinguishes quality.
//   4. Robustness     - the RANKING of artifacts is stable when every weight is
//                        perturbed +/-50%. If the order is robust to the exact
//                        weights, hand-picking them is acceptable.
//   5. Signal liveness- every signal demonstrably moves the score: a pair of
//                        artifacts differing in exactly one signal must score
//                        differently. Catches dead/decorative signals.
//
// This sits ABOVE Tier 0: Tier 0 says "we measured the whole real flow"; Tier M
// says "the way we score that measurement is sane, discriminating, robust, and
// fully wired".
// ===========================================================================

/// Build a `PathMetrics` directly from signal values (for synthetic tests).
fn pm(keystrokes: u32, decisions: u32, screens: u32, reaches_ready: bool) -> PathMetrics {
    PathMetrics {
        keystrokes,
        decisions,
        screens,
        external_boundaries: 0,
        reaches_ready,
    }
}

/// Build a `ScreenMetrics` directly from signal values (for synthetic tests).
fn sm(
    word_count: u32,
    is_yesno: bool,
    keyhint_consistent: bool,
    has_escape_hatch: bool,
) -> ScreenMetrics {
    ScreenMetrics {
        label: "synthetic",
        line_count: word_count / 8 + 1,
        word_count,
        is_yesno,
        keyhint_consistent,
        has_escape_hatch,
    }
}

include!("onboarding_eval_helpers_01.rs");

#[path = "onboarding_eval/screen_quality.rs"]
mod screen_quality;
use screen_quality::*;
#[path = "onboarding_eval/flow_graph.rs"]
mod flow_graph;
use flow_graph::*;
#[path = "onboarding_eval/reading_load.rs"]
mod reading_load;
use reading_load::*;
#[path = "onboarding_eval/action_clarity.rs"]
mod action_clarity;
use action_clarity::*;
#[path = "onboarding_eval/recovery_timing.rs"]
mod recovery_timing;
use recovery_timing::*;
#[path = "onboarding_eval/accessibility.rs"]
mod accessibility;
use accessibility::*;
#[path = "onboarding_eval/calibration.rs"]
mod calibration;
#[path = "onboarding_eval/flow_fidelity.rs"]
mod flow_fidelity;
#[path = "onboarding_eval/monotonicity.rs"]
mod monotonicity;
#[path = "onboarding_eval/scorecard.rs"]
mod scorecard;
#[path = "onboarding_eval/signal_catalog.rs"]
mod signal_catalog;
use signal_catalog::*;
#[path = "onboarding_eval/signal_coverage.rs"]
mod signal_coverage;
