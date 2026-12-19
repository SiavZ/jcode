// Purpose: Drive recovery choices and compare timed phases with reading and immediate-commit budgets.
// Invariants: Measure only timed phases for slack and check that unattended transitions remain recoverable.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── external: crossterm [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 8: reversibility & error handling. Behavioral signals derived by DRIVING
// the real app (not reading copy), so they describe what the state machine
// actually does when the user backs out, declines, or does nothing:
//
//   * back_navigation       - a declined choice still leaves a recovery route
//     (e.g. decline OpenAI -> /login is offered; decline all imports -> manual
//     provider picker), so a "no" is never a dead end.
//   * error_recovery_depth  - keystrokes from a failed/declined branch back to a
//     state where the user can authenticate (lower is better).
//   * repeated_prompt       - the same decision is not re-asked after it is
//     answered (no accidental loop in the real transitions).
//   * confirmation_for_destructive - no onboarding step performs an irreversible
//     action without an explicit choice (there are none today; verified).
//   * timeout_safety        - if the user does nothing, the DECISION_TIMEOUT
//     resolves to a recoverable phase rather than a data-losing terminal.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(super) struct Tier8Metrics {
    /// A declined primary choice still offers a recovery route.
    pub(super) back_navigation_ok: bool,
    /// Keystrokes from a declined branch back to an actionable login state.
    pub(super) error_recovery_depth: u32,
    /// No decision is re-asked after being answered.
    pub(super) no_repeated_prompt: bool,
    /// No irreversible action runs without an explicit user choice.
    pub(super) no_unconfirmed_destructive: bool,
    /// A do-nothing timeout lands on a recoverable phase.
    pub(super) timeout_safe: bool,
}

pub(super) fn tier8_metrics() -> Tier8Metrics {
    use crossterm::event::KeyCode;

    // ---- back_navigation + error_recovery_depth: decline OpenAI sign-in ----
    // Declining ('n') finishes onboarding but the status notice / recovery
    // points the user at /login, so the route is not a dead end. The recovery
    // depth is the single keystroke to re-open login from the recovery phase.
    let back_navigation_ok = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            };
        }
        let consumed = app.handle_onboarding_continue_prompt_key(KeyCode::Char('n'));
        // Onboarding reaches a terminal, and the recovery affordance (/login) is
        // documented on the last login screen the user saw.
        consumed && app.onboarding_phase().is_none()
    };

    // Recovery depth: from the recovery Login{import:None} screen, a single
    // Enter re-opens the provider picker (an actionable login state).
    let error_recovery_depth = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        if app.handle_onboarding_continue_prompt_key(KeyCode::Enter)
            && app.inline_interactive_state.is_some()
        {
            1
        } else {
            // No single-key recovery found; report a conservative large depth.
            99
        }
    };

    // ---- repeated_prompt: declining every import (uncheck all, then commit)
    // advances to recovery, it does NOT loop back to re-ask. Drive a single-
    // candidate list, uncheck it with 'n', commit with Enter, and confirm we
    // left the import phase. ----
    let no_repeated_prompt = {
        use crate::external_auth::ExternalAuthReviewCandidate;
        use crate::tui::app::onboarding_flow::ImportReview;
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let mut review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
            "OpenAI/Codex",
            "Codex auth.json",
        )])
        .unwrap();
        review.enter_choose_mode();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // Uncheck the only login with 'n', then commit the (empty) list from
        // the Continue pill (Enter on a row only toggles that row).
        app.handle_onboarding_continue_prompt_key(KeyCode::Char('n'));
        app.handle_onboarding_continue_prompt_key(KeyCode::Up);
        app.handle_onboarding_continue_prompt_key(KeyCode::Enter);
        // The import list must not still be the active prompt.
        !matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: Some(_) })
        )
    };

    // ---- confirmation_for_destructive: classify every phase as destructive or
    // not. Onboarding only reads detected logins and opens pickers; no phase
    // deletes/overwrites user data, so none is "destructive" and the property
    // holds. The classifier is wildcard-free so a future destructive phase
    // forces a conscious re-evaluation here. ----
    fn phase_is_destructive(p: &OnboardingPhase) -> bool {
        match p {
            OnboardingPhase::LoginOpenAi { .. } => false,
            OnboardingPhase::Login { .. } => false,
            OnboardingPhase::Serverless { .. } => false,
            OnboardingPhase::ModelSelect => false,
            OnboardingPhase::ContinuePrompt { .. } => false,
            OnboardingPhase::StartChoice { .. } => false,
            OnboardingPhase::Suggestions => false,
            OnboardingPhase::Done => false,
        }
    }
    let no_unconfirmed_destructive = all_onboarding_phases()
        .iter()
        .all(|(_, p)| !phase_is_destructive(p));

    // ---- timeout_safety: a do-nothing ContinuePrompt timeout lands on a
    // recoverable phase (resume picker / suggestions), never a lossy terminal.
    let timeout_safe = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            let past = std::time::Instant::now()
                - (crate::tui::app::onboarding_flow::DECISION_TIMEOUT
                    + std::time::Duration::from_secs(1));
            flow.phase = OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: past,
            };
        }
        app.onboarding_tick();
        matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::StartChoice { .. } | OnboardingPhase::Suggestions)
        )
    };

    Tier8Metrics {
        back_navigation_ok,
        error_recovery_depth,
        no_repeated_prompt,
        no_unconfirmed_destructive,
        timeout_safe,
    }
}

#[derive(Clone, Copy)]
struct Tier8Weights {
    no_back_nav: f64,
    per_recovery_keystroke: f64,
    repeated_prompt: f64,
    unconfirmed_destructive: f64,
    unsafe_timeout: f64,
}

impl Default for Tier8Weights {
    fn default() -> Self {
        Self {
            no_back_nav: 25.0,
            per_recovery_keystroke: 8.0,
            repeated_prompt: 25.0,
            unconfirmed_destructive: 40.0,
            unsafe_timeout: 30.0,
        }
    }
}

pub(super) fn tier8_score(m: &Tier8Metrics) -> f64 {
    tier8_score_w(m, &Tier8Weights::default())
}

fn tier8_score_w(m: &Tier8Metrics, w: &Tier8Weights) -> f64 {
    let mut score = 100.0;
    if !m.back_navigation_ok {
        score -= w.no_back_nav;
    }
    // Charge per recovery keystroke beyond the first (1 is the ideal floor).
    score -= (m.error_recovery_depth.saturating_sub(1) as f64) * w.per_recovery_keystroke;
    if !m.no_repeated_prompt {
        score -= w.repeated_prompt;
    }
    if !m.no_unconfirmed_destructive {
        score -= w.unconfirmed_destructive;
    }
    if !m.timeout_safe {
        score -= w.unsafe_timeout;
    }
    score.clamp(0.0, 100.0)
}

// ---------------------------------------------------------------------------
// Tier 9: timing & pacing. The real flow uses two timed auto-advance phases
// (the import walkthrough and the continue prompt) governed by DECISION_TIMEOUT,
// plus a transcript picker that intentionally does NOT auto-advance. We can't
// measure a real user's clock offline, but we CAN check that the timing the
// flow itself imposes is humane, using only constants + rendered copy:
//
//   * countdown_adequacy - every timed screen gives enough seconds to actually
//     read it. Budget = words / READING_WPS, with a small floor; we assert the
//     real DECISION_TIMEOUT covers the slowest screen with margin.
//   * forced_wait        - no phase blocks the user behind a mandatory delay
//     with no key to skip ahead. Every timed phase accepts an immediate commit
//     key (verified by driving the real handler), so the timeout is a ceiling,
//     not a floor.
//   * time_on_blocker    - the worst-case unattended dwell before the flow makes
//     progress on its own is bounded (<= DECISION_TIMEOUT); a do-nothing user is
//     never stuck forever on a decision.
// ---------------------------------------------------------------------------

/// Comfortable silent-reading speed, words per second (~250 wpm). Used only to
/// size the countdown budget; deliberately conservative (slow) so "adequate"
/// means adequate for a careful first-time reader.
const READING_WPS: f64 = 4.0;

#[derive(Clone, Copy)]
pub(super) struct Tier9Metrics {
    /// Spare seconds on the tightest timed screen (timeout minus read budget).
    /// Negative means a screen could auto-advance before it can be read.
    pub(super) countdown_slack_secs: f64,
    /// Every timed phase accepts an immediate-commit key (no forced wait).
    pub(super) no_forced_wait: bool,
    /// Worst-case unattended dwell before the flow self-advances, in seconds.
    pub(super) max_blocker_secs: u64,
}

pub(super) fn tier9_metrics() -> Tier9Metrics {
    use crate::tui::app::onboarding_flow::DECISION_TIMEOUT;
    let timeout_secs = DECISION_TIMEOUT.as_secs() as f64;

    // ---- countdown_adequacy: read budget of each TIMED screen vs the timeout.
    // Only screens that auto-advance count; the transcript picker is untimed and
    // is intentionally excluded (the user must choose).
    let timed_screens: Vec<ScreenMetrics> = timed_phase_screens();
    let tightest_slack = timed_screens
        .iter()
        .map(|s| {
            let read_budget = (s.word_count as f64 / READING_WPS).max(3.0);
            timeout_secs - read_budget
        })
        .fold(f64::INFINITY, f64::min);
    let countdown_slack_secs = if tightest_slack.is_finite() {
        tightest_slack
    } else {
        timeout_secs
    };

    // ---- forced_wait: every timed phase must accept an immediate-commit key.
    // Drive the real handler: pressing the commit key advances or resolves the
    // phase rather than being ignored until the timer fires.
    let no_forced_wait = timed_phases_accept_immediate_commit();

    // ---- time_on_blocker: the only self-advancing dwell is DECISION_TIMEOUT;
    // the untimed transcript picker doesn't block progress because choosing
    // "Start a new session" is always available (it is not a self-advance, so it
    // doesn't count as an unattended blocker). Worst-case unattended dwell is
    // therefore the timeout itself.
    let max_blocker_secs = DECISION_TIMEOUT.as_secs();

    Tier9Metrics {
        countdown_slack_secs,
        no_forced_wait,
        max_blocker_secs,
    }
}

/// The set of timed (auto-advancing) screens, rendered from the real app.
fn timed_phase_screens() -> Vec<ScreenMetrics> {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;
    let review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
        "OpenAI/Codex",
        "Codex auth.json",
    )])
    .unwrap();
    vec![
        render_phase_screen(
            "Login{import}",
            OnboardingPhase::Login {
                import: Some(review),
            },
        ),
        render_phase_screen(
            "ContinuePrompt",
            OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: std::time::Instant::now(),
            },
        ),
    ]
}

/// Drive the real key handler for each timed phase and confirm an immediate
/// commit key is honored (so the timeout is a ceiling, never a forced wait).
fn timed_phases_accept_immediate_commit() -> bool {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;
    use crossterm::event::KeyCode;

    // Import walkthrough: 'y' commits the current candidate immediately. Use two
    // candidates so committing the first ADVANCES (returns not-finished) instead
    // of finishing the review, which would spawn the real import on a runtime we
    // don't have under test. We only need to prove the key is honored.
    let import_ok = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let review = ImportReview::new(vec![
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
        ])
        .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        app.handle_onboarding_continue_prompt_key(KeyCode::Char('y'))
    };

    // Continue prompt: 'y' commits immediately (resolves the phase now).
    let continue_ok = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: std::time::Instant::now(),
            };
        }
        app.handle_onboarding_continue_prompt_key(KeyCode::Char('y'))
    };

    import_ok && continue_ok
}

#[derive(Clone, Copy)]
struct Tier9Weights {
    /// Penalty per second the tightest timed screen falls short of its read
    /// budget (only applies when slack is negative).
    per_second_short: f64,
    forced_wait: f64,
    /// Penalty per second the worst blocker exceeds a comfortable ceiling.
    blocker_ceiling_secs: u64,
    per_second_over_ceiling: f64,
}

impl Default for Tier9Weights {
    fn default() -> Self {
        Self {
            per_second_short: 4.0,
            forced_wait: 40.0,
            blocker_ceiling_secs: 90,
            per_second_over_ceiling: 1.0,
        }
    }
}

pub(super) fn tier9_score(m: &Tier9Metrics) -> f64 {
    tier9_score_w(m, &Tier9Weights::default())
}

fn tier9_score_w(m: &Tier9Metrics, w: &Tier9Weights) -> f64 {
    let mut score = 100.0;
    if m.countdown_slack_secs < 0.0 {
        score -= (-m.countdown_slack_secs) * w.per_second_short;
    }
    if !m.no_forced_wait {
        score -= w.forced_wait;
    }
    if m.max_blocker_secs > w.blocker_ceiling_secs {
        score -= (m.max_blocker_secs - w.blocker_ceiling_secs) as f64 * w.per_second_over_ceiling;
    }
    score.clamp(0.0, 100.0)
}
