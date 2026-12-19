// Purpose: Classify candidate signals and bind scored features to explicit ownership and rationale.
// Invariants: Keep scored, deferred and rejected entries distinguishable for coverage and liveness checks.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_catalog.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
// ===========================================================================
// Signal Coverage system. Answers "did we capture all the signals that matter,
// and is every signal we claim to score actually wired in?"
//
// Completeness ("are there signals we never thought of?") is fundamentally
// unprovable by a test, so instead we make the KNOWN universe explicit and add
// tripwires that force new product surface into a conscious decision:
//
//   Layer A  Registry  - every candidate signal declared as Scored / Deferred /
//                        Rejected, each with a rationale. Turns silent omission
//                        into a reviewable choice.
//   Layer B  Metrics   - scored-coverage ratio, liveness binding (a Scored
//                        signal must move the score), mapping (a Scored signal
//                        must apply to a real screen/path).
//   Layer C  Probe     - scans the REAL rendered screens for feature classes
//                        (options, countdown, list, command). Any feature class
//                        present on screen must be owned by a registry signal,
//                        so a new on-screen dimension cannot appear unmeasured.
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SignalStatus {
    /// Wired into Tier 1 or Tier 3 today.
    Scored,
    /// Known to matter, deliberately not scored yet (with a reason).
    Deferred,
    /// Considered and intentionally excluded from scope (with a reason).
    Rejected,
}

/// A feature class that can be detected directly from a rendered screen. Used
/// by Layer C to verify every on-screen dimension is owned by a signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum FeatureClass {
    /// Yes/No or other selectable options are shown.
    InteractiveOptions,
    /// A countdown / numeric auto-advance is shown.
    Countdown,
    /// A numbered or multi-item list is shown.
    List,
    /// A typed command (e.g. "/login") is shown.
    Command,
    /// A free-text input / filter field is shown (e.g. the provider picker's
    /// type-to-filter box, or an API-key entry line).
    InputField,
    /// None of the above structural features (plain prose only).
    None,
}

pub(super) struct SignalSpec {
    pub(super) name: &'static str,
    pub(super) status: SignalStatus,
    /// Which scoring field it feeds (for Scored) or why not (Deferred/Rejected).
    pub(super) rationale: &'static str,
    /// The on-screen feature class this signal is responsible for measuring, if
    /// any. `None` means the signal is structural (counts) rather than tied to a
    /// visible feature class.
    pub(super) owns_feature: FeatureClass,
}

/// Layer A: the declared signal universe for onboarding efficiency.
pub(super) fn signal_registry() -> Vec<SignalSpec> {
    use FeatureClass::*;
    use SignalStatus::*;
    vec![
        // ---- Scored (wired into Tier 1) ----
        SignalSpec {
            name: "keystrokes",
            status: Scored,
            rationale: "Tier1.per_keystroke",
            owns_feature: None,
        },
        SignalSpec {
            name: "decisions",
            status: Scored,
            rationale: "Tier1.per_decision",
            owns_feature: InteractiveOptions,
        },
        SignalSpec {
            name: "screens",
            status: Scored,
            rationale: "Tier1.per_extra_screen",
            owns_feature: None,
        },
        SignalSpec {
            name: "reaches_ready",
            status: Scored,
            rationale: "Tier1.not_ready",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 3) ----
        SignalSpec {
            name: "word_count",
            status: Scored,
            rationale: "Tier3.per_excess_word (reading load)",
            owns_feature: None,
        },
        SignalSpec {
            name: "keyhint_consistency",
            status: Scored,
            rationale: "Tier3.inconsistent_keyhint",
            owns_feature: None,
        },
        SignalSpec {
            name: "escape_hatch",
            status: Scored,
            rationale: "Tier3.no_escape_hatch",
            owns_feature: Command,
        },
        SignalSpec {
            name: "countdown_present",
            status: Scored,
            rationale: "covered via word_count + keyhint on timed yes/no screens",
            owns_feature: Countdown,
        },
        SignalSpec {
            name: "suggestion_list",
            status: Scored,
            rationale: "covered via word_count on the Suggestions screen",
            owns_feature: List,
        },
        // ---- Scored (wired into Tier 4: content & robustness) ----
        SignalSpec {
            name: "terminology_consistency",
            status: Scored,
            rationale: "Tier4.inconsistent_terminology (one verb for 'log in' across screens)",
            owns_feature: None,
        },
        SignalSpec {
            name: "progress_visibility",
            status: Scored,
            rationale: "Tier4.no_progress ('N of M' in multi-step contexts)",
            owns_feature: None,
        },
        SignalSpec {
            name: "default_safety",
            status: Scored,
            rationale: "Tier4.unsafe_default (timed auto-commit lands on a recoverable outcome)",
            owns_feature: None,
        },
        SignalSpec {
            name: "narrow_terminal_safety",
            status: Scored,
            rationale: "Tier4.narrow_breaks (core Yes/No options survive a 50-col terminal)",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 5: path efficiency over the flow graph) ----
        SignalSpec {
            name: "min_vs_actual_path",
            status: Scored,
            rationale: "Tier5.per_excess_keystroke (default path vs graph-shortest to ready)",
            owns_feature: None,
        },
        SignalSpec {
            name: "first_input_latency",
            status: Scored,
            rationale: "Tier5.per_latency_keystroke (keystrokes before the first real action)",
            owns_feature: None,
        },
        SignalSpec {
            name: "irreducible_decisions",
            status: Scored,
            rationale: "Tier5.per_irreducible_decision (forced choices with no auto default)",
            owns_feature: None,
        },
        SignalSpec {
            name: "dead_end_screens",
            status: Scored,
            rationale: "Tier5.per_dead_end (non-terminal node with no forward edge)",
            owns_feature: None,
        },
        SignalSpec {
            name: "cycle_freedom",
            status: Scored,
            rationale: "Tier5.has_cycle (flow graph must be a DAG)",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 6: cognitive load per screen) ----
        SignalSpec {
            name: "reading_grade_level",
            status: Scored,
            rationale: "Tier6.per_excess_grade (Flesch-Kincaid over real body prose)",
            owns_feature: None,
        },
        SignalSpec {
            name: "options_per_screen",
            status: Scored,
            rationale: "Tier6.per_excess_option (Hick's law on simultaneous choices)",
            owns_feature: InteractiveOptions,
        },
        SignalSpec {
            name: "jargon_density",
            status: Scored,
            rationale: "Tier6.per_jargon_per_100w (unexplained technical terms)",
            owns_feature: None,
        },
        SignalSpec {
            name: "new_concepts_per_screen",
            status: Scored,
            rationale: "Tier6.per_excess_concept (distinct domain concepts introduced)",
            owns_feature: None,
        },
        SignalSpec {
            name: "number_of_questions",
            status: Scored,
            rationale: "Tier6.per_question_over_one (interrogatives to resolve)",
            owns_feature: None,
        },
        SignalSpec {
            name: "negation_count",
            status: Scored,
            rationale: "Tier6.per_negation (confusing don't/not/never phrasing)",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 7: clarity & guidance) ----
        SignalSpec {
            name: "single_primary_action",
            status: Scored,
            rationale: "Tier7.per_extra_action (one CTA/question per screen)",
            owns_feature: None,
        },
        SignalSpec {
            name: "action_verb_clarity",
            status: Scored,
            rationale: "Tier7.verb_unclear (instructions lead with an imperative verb)",
            owns_feature: None,
        },
        SignalSpec {
            name: "next_step_visibility",
            status: Scored,
            rationale: "Tier7.no_next_step (screen says what happens next)",
            owns_feature: None,
        },
        SignalSpec {
            name: "expectation_setting",
            status: Scored,
            rationale: "Tier7.no_expectation (multi-step context states scope up front)",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 8: reversibility & error handling) ----
        SignalSpec {
            name: "back_navigation",
            status: Scored,
            rationale: "Tier8.no_back_nav (a declined choice still offers a real recovery route, driven on the app)",
            owns_feature: None,
        },
        SignalSpec {
            name: "error_recovery_depth",
            status: Scored,
            rationale: "Tier8.per_recovery_keystroke (keystrokes from a declined branch back to an actionable login state)",
            owns_feature: None,
        },
        SignalSpec {
            name: "repeated_prompt",
            status: Scored,
            rationale: "Tier8.repeated_prompt (an answered decision is not re-asked in the real transitions)",
            owns_feature: None,
        },
        SignalSpec {
            name: "confirmation_for_destructive",
            status: Scored,
            rationale: "Tier8.unconfirmed_destructive (wildcard-free phase classifier: no phase mutates user data without a choice)",
            owns_feature: None,
        },
        SignalSpec {
            name: "timeout_safety",
            status: Scored,
            rationale: "Tier8.unsafe_timeout (do-nothing DECISION_TIMEOUT lands on a recoverable phase)",
            owns_feature: None,
        },
        // ---- Scored (wired into Tier 9: timing & pacing) ----
        SignalSpec {
            name: "countdown_adequacy",
            status: Scored,
            rationale: "Tier9.per_second_short (DECISION_TIMEOUT covers each timed screen's read budget at READING_WPS)",
            owns_feature: None,
        },
        SignalSpec {
            name: "forced_wait",
            status: Scored,
            rationale: "Tier9.forced_wait (every timed phase honors an immediate-commit key, verified on the app)",
            owns_feature: None,
        },
        SignalSpec {
            name: "time_on_blocker",
            status: Scored,
            rationale: "Tier9.per_second_over_ceiling (worst-case unattended dwell is bounded by DECISION_TIMEOUT)",
            owns_feature: None,
        },
        // ---- Scored (Layer C: structural / on-screen feature ownership) ----
        // These bind a registry signal to a specific on-screen feature class so
        // the completeness tripwire (Layer C) can prove every visible structural
        // dimension is owned. They drive the REAL full-app render of the provider
        // picker, a surface the welcome card alone never shows.
        SignalSpec {
            name: "interactive_options",
            status: Scored,
            rationale: "owns the Yes/No selector class (also counted by Tier1.decisions)",
            owns_feature: InteractiveOptions,
        },
        SignalSpec {
            name: "command_affordance",
            status: Scored,
            rationale: "owns typed-command screens (/login, /model); also Tier3.escape_hatch",
            owns_feature: Command,
        },
        SignalSpec {
            name: "input_field_present",
            status: Scored,
            rationale: "owns the provider picker's type-to-filter input surface (full-app render)",
            owns_feature: InputField,
        },
        // ---- Scored (wired into Tier 10: accessibility & robustness) ----
        SignalSpec {
            name: "no_unicode_dependence",
            status: Scored,
            rationale: "Tier10.per_nonascii_prose_char (load-bearing prose is ASCII-legible; logo is decorative)",
            owns_feature: None,
        },
        SignalSpec {
            name: "color_independence",
            status: Scored,
            rationale: "Tier10.color_dependent (selection marked by a non-color video attribute, verified on the buffer)",
            owns_feature: None,
        },
        SignalSpec {
            name: "screen_reader_order",
            status: Scored,
            rationale: "Tier10.illogical_order (prose precedes the action row for linear reading)",
            owns_feature: None,
        },
        // ---- Deferred (matters, not yet scored, with reason) ----
        // ---- Rejected (out of scope by construction) ----
        SignalSpec {
            name: "color_contrast",
            status: Rejected,
            rationale: "not derivable from the text buffer the evaluator reads",
            owns_feature: None,
        },
        SignalSpec {
            name: "visual_hierarchy",
            status: Rejected,
            rationale: "layout/eye-tracking concern; not measurable offline without users",
            owns_feature: None,
        },
        // These are genuinely valuable but FUNDAMENTALLY need real users or live
        // telemetry, which this evaluator refuses to collect by design. Listing
        // them keeps the rejection conscious (not a silent omission) and documents
        // exactly why each is out of scope for an offline, data-free evaluator.
        SignalSpec {
            name: "actual_completion_rate",
            status: Rejected,
            rationale: "needs a real-user funnel; the evaluator scores the artifact, never collects user data",
            owns_feature: None,
        },
        SignalSpec {
            name: "time_to_value_real",
            status: Rejected,
            rationale: "wall-clock time-to-first-value needs live telemetry; we only bound the flow's own timing (Tier 9)",
            owns_feature: None,
        },
        SignalSpec {
            name: "subjective_confusion",
            status: Rejected,
            rationale: "needs surveys / think-aloud; proxied (not replaced) by Tier 6 cognitive-load signals",
            owns_feature: None,
        },
        SignalSpec {
            name: "drop_off_point",
            status: Rejected,
            rationale: "needs analytics on real sessions; proxied structurally by Tier 5 dead_end_screens",
            owns_feature: None,
        },
    ]
}
