// Purpose: Measure real welcome copy, key hints, escape options, default safety and narrow layout.
// Invariants: Strip chrome consistently for prose metrics and test timeout behavior against the real flow.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/calibration.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 3: per-screen quality, scored from the REAL rendered copy.
// ---------------------------------------------------------------------------

/// The canonical Yes/No selector affordance. The real screens render the
/// choice as a pair of rounded lozenge pills (`◖ Yes ◗   ◖ No ◗`); the selected
/// option is a filled capsule and the other a hollow outline, so the selection
/// is shown VISUALLY, not via a sentence. Tier 3 checks every yes/no screen
/// renders this same pill row (consistency = lower learning cost).
const CANONICAL_YESNO_PILL: &str = "Yes \u{25D7}";
/// A pill end-cap glyph (the rounded lozenge end), signalling the capsule shape.
const YESNO_PILL_CHEVRON: &str = "\u{25D6}";

pub(super) struct ScreenMetrics {
    pub(super) label: &'static str,
    pub(super) line_count: u32,
    pub(super) word_count: u32,
    pub(super) is_yesno: bool,
    pub(super) keyhint_consistent: bool,
    pub(super) has_escape_hatch: bool,
}

pub(super) fn render_phase_screen(label: &'static str, phase: OnboardingPhase) -> ScreenMetrics {
    let app = app_in_phase(phase);
    let text = render_onboarding_text(&app, 80, 30);
    let is_yesno =
        text.contains(CANONICAL_YESNO_PILL) || text.contains("Yes") && text.contains("No");
    // Reading load must be measured from the human body prose only, NOT the raw
    // buffer. The raw buffer also contains the decorative idle donut, whose lit
    // glyph count varies with wall-clock `animation_elapsed()` (so the raw count
    // is both non-deterministic AND counts pure decoration as "words to read").
    // `body_prose_lines` strips the telemetry header, the ASCII art, and the
    // Yes/No pill row, leaving exactly the sentences the user must read - the
    // same chrome-stripping Tier 6 already relies on.
    let prose = body_prose_lines(&text);
    let line_count = prose.len() as u32;
    let word_count = prose
        .iter()
        .map(|l| l.split_whitespace().count())
        .sum::<usize>() as u32;
    // A yes/no screen is consistent when it renders one of the two canonical
    // affordances:
    //   * the single-prompt pill row: `◖ Yes ◗` / `◖ No ◗` lozenge capsules, or
    //   * the per-login import list: a "Yes"/"No" header above filled/hollow
    //     circle columns, with a `> ` cursor gutter for movability.
    let canonical_pill = text.contains(CANONICAL_YESNO_PILL)
        && text.contains("No \u{25D7}")
        && text.contains(YESNO_PILL_CHEVRON);
    let canonical_import_list = text.contains('●') && text.contains('○') && text.contains("> ");
    let keyhint_consistent = !is_yesno || canonical_pill || canonical_import_list;
    let lower = text.to_ascii_lowercase();
    let has_escape_hatch = lower.contains("skip")
        || lower.contains("anytime")
        || lower.contains("/login")
        || lower.contains("optional")
        || lower.contains("type anything");
    ScreenMetrics {
        label,
        line_count,
        word_count,
        is_yesno,
        keyhint_consistent,
        has_escape_hatch,
    }
}

/// Tier 3 score for one screen, 0..=100. Reading load dominates; consistency and
/// an escape hatch are smaller bonuses.
pub(super) fn tier3_screen_score(m: &ScreenMetrics) -> f64 {
    tier3_screen_score_w(m, &Tier3Weights::default())
}

/// Tunable Tier 3 weights, factored out for sensitivity analysis.
#[derive(Clone, Copy)]
pub(super) struct Tier3Weights {
    pub(super) word_budget: u32,
    pub(super) per_excess_word: f64,
    pub(super) inconsistent_keyhint: f64,
    pub(super) no_escape_hatch: f64,
}

impl Default for Tier3Weights {
    fn default() -> Self {
        Self {
            word_budget: 45,
            per_excess_word: 1.2,
            inconsistent_keyhint: 15.0,
            no_escape_hatch: 10.0,
        }
    }
}

pub(super) fn tier3_screen_score_w(m: &ScreenMetrics, w: &Tier3Weights) -> f64 {
    let mut score = 100.0;
    // Reading load: the telemetry header (~3 lines) is fixed overhead, so a
    // lean screen sits around 8-12 lines. Penalize words past a comfortable
    // budget (telemetry + title + one prompt + options + hint).
    if m.word_count > w.word_budget {
        score -= (m.word_count - w.word_budget) as f64 * w.per_excess_word;
    }
    if m.is_yesno && !m.keyhint_consistent {
        score -= w.inconsistent_keyhint;
    }
    if !m.has_escape_hatch {
        score -= w.no_escape_hatch;
    }
    score.clamp(0.0, 100.0)
}

/// Screens we score for Tier 3. Each is a real, user-visible welcome screen.
pub(super) fn tier3_screens() -> Vec<ScreenMetrics> {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;
    let now = std::time::Instant::now();
    let review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
        "OpenAI/Codex",
        "Codex auth.json",
    )])
    .unwrap();
    vec![
        render_phase_screen(
            "LoginOpenAi",
            OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            },
        ),
        render_phase_screen(
            "Login{import}",
            OnboardingPhase::Login {
                import: Some(review),
            },
        ),
        render_phase_screen("Login{recovery}", OnboardingPhase::Login { import: None }),
        render_phase_screen(
            "ContinuePrompt",
            OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: now,
            },
        ),
        render_phase_screen("Suggestions", OnboardingPhase::Suggestions),
        render_phase_screen(
            "Serverless",
            OnboardingPhase::Serverless {
                page: crate::tui::app::onboarding_serverless::ServerlessPage::new(
                    None,
                    vec![("you@example.com".into(), "Codex".into())],
                ),
            },
        ),
    ]
}

// ---------------------------------------------------------------------------
// Tier 4: content & robustness. Cross-screen and behavioral signals that the
// per-screen Tier 3 rubric cannot see, each measured from the REAL screens or
// by driving the REAL app:
//
//   * terminology_consistency - the same concept is named the same way across
//     every screen (e.g. the human prose says "log in", never also "sign in").
//   * progress_visibility      - a multi-step context tells the user where they
//     are ("Login 1 of 2"), so a sequence never feels open-ended.
//   * default_safety           - when a timed decision auto-commits, the default
//     lands on a non-destructive / recoverable outcome.
//   * narrow_terminal_safety   - the core affordances (the Yes/No options) still
//     render on a cramped terminal.
//
// These are deliberately the signals that ARE derivable offline. Several
// neighbours (min-path overhead, back-navigation depth, jargon density) are
// left Deferred in the registry because an honest measurement needs more
// machinery than we have; we do not fake them as Scored.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(super) struct Tier4Metrics {
    /// The login concept is phrased consistently across all welcome screens.
    pub(super) terminology_consistent: bool,
    /// A multi-step context surfaces "N of M" position.
    pub(super) progress_visible: bool,
    /// A timed auto-commit resolves to a non-destructive default.
    pub(super) default_safe: bool,
    /// The Yes/No options survive a cramped (50-col) terminal.
    pub(super) narrow_options_survive: bool,
}

/// Detect whether the human-facing prose names the login concept consistently.
/// The canonical phrasing is the two-word verb "log in". A drift to "sign in"
/// or the one-word "login" *as a verb in prose* (the `/login` command is fine)
/// is an inconsistency. Measured over the real rendered welcome screens.
fn terminology_is_consistent(screens: &[(&'static str, String)]) -> bool {
    for (_, text) in screens {
        let lower = text.to_ascii_lowercase();
        // A competing synonym for the same action is a hard inconsistency.
        if lower.contains("sign in") || lower.contains("sign-in") || lower.contains("log on") {
            return false;
        }
        // "login" as a standalone prose word (not the `/login` command, the
        // "Login N of M" progress label, or the legitimate NOUN) would compete
        // with the verb "log in". English distinguishes the noun "a login" / "N
        // logins" (a stored credential) from the verb "to log in"; only the verb
        // spelling "login" is the drift we guard against.
        let words: Vec<&str> = lower.split_whitespace().collect();
        for (i, raw) in words.iter().enumerate() {
            let w = raw.trim_matches(|c: char| !c.is_ascii_alphabetic());
            // Plural "logins" is unambiguously the noun (credentials), allowed.
            if w == "logins" {
                continue;
            }
            if w == "login" {
                // Allowed: the `/login` command token and the "Login N of M"
                // progress header. Both are recognizable by their surroundings.
                let is_command = raw.contains('/');
                let is_progress_header =
                    lower.contains("login 1 of") || lower.contains("login 2 of");
                // Allowed: the NOUN "login" (a credential), recognizable when
                // preceded by a determiner/quantifier ("existing login", "1
                // login", "a login", "your login").
                let prev = i
                    .checked_sub(1)
                    .and_then(|j| words.get(j))
                    .copied()
                    .unwrap_or("");
                let prev_w = prev.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                let is_noun = matches!(
                    prev_w,
                    "existing" | "detected" | "saved" | "selected" | "a" | "an" | "your" | "one"
                ) || prev_w.chars().all(|c| c.is_ascii_digit()) && !prev_w.is_empty();
                if !is_command && !is_progress_header && !is_noun {
                    return false;
                }
            }
        }
    }
    true
}

/// Compute the four Tier 4 signals by reading the real screens and driving the
/// real app. `with_temp_jcode_home` must already be active.
pub(super) fn tier4_metrics() -> Tier4Metrics {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    // ---- terminology_consistency: scan every welcome screen's prose ----
    let terminology_consistent = terminology_is_consistent(&all_welcome_screen_texts());

    // ---- progress_visibility: the multi-login import is a multi-step context
    // and must set scope up front. The default summary screen does this by
    // (a) stating the total in the headline ("We found N existing logins") and
    // (b) showing all N logins as visible rows at once, so the user always
    // knows how many there are and what they are. We verify both: the counted
    // headline AND that every detected login is actually listed. Rendered from
    // the real screen. ----
    let review = ImportReview::new(vec![
        ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
        ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
    ])
    .unwrap();
    let multi = app_in_phase(OnboardingPhase::Login {
        import: Some(review),
    });
    let multi_text = render_onboarding_text(&multi, 80, 30).to_ascii_lowercase();
    let states_total = multi_text.contains("we found 2 existing logins");
    let lists_all = multi_text.contains("openai/codex") && multi_text.contains("claude");
    let progress_visible = states_total && lists_all;

    // ---- default_safety: drive the real ContinuePrompt timeout. The highlighted
    // default is "Yes", and a timeout must resolve to a non-destructive outcome
    // (open the resume picker), never silently discard the user's history. ----
    let default_safe = {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            // Place the prompt in the past so the decision has already timed out.
            let past = std::time::Instant::now()
                - (crate::tui::app::onboarding_flow::DECISION_TIMEOUT
                    + std::time::Duration::from_secs(1));
            flow.phase = OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: past,
            };
        }
        // Tick the flow: the timeout fires and auto-commits the highlighted Yes.
        app.onboarding_tick();
        // A SAFE default lands on a recoverable phase the user can still act on
        // (the resume picker, or the suggestion cards when no transcript exists)
        // rather than a terminal that silently discards their session. An UNSAFE
        // default would be `Done` (login/session lost) or leaving the flow.
        matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::StartChoice { .. } | OnboardingPhase::Suggestions)
        )
    };

    // ---- narrow_terminal_safety: all 4 login choices must still render
    // on a cramped 50-col terminal (real renderer, smaller buffer). ----
    let narrow = app_in_phase(OnboardingPhase::LoginOpenAi {
        choice: crate::tui::OnboardingLoginChoice::OpenAi,
    });
    let narrow_text = render_onboarding_text(&narrow, 50, 30);
    let narrow_options_survive = narrow_text.contains("OpenAI")
        && narrow_text.contains("Claude")
        && narrow_text.contains("API key")
        && narrow_text.contains("Skip");

    Tier4Metrics {
        terminology_consistent,
        progress_visible,
        default_safe,
        narrow_options_survive,
    }
}

/// Tunable Tier 4 weights, factored out for the meta sensitivity analysis.
#[derive(Clone, Copy)]
struct Tier4Weights {
    inconsistent_terminology: f64,
    no_progress: f64,
    unsafe_default: f64,
    narrow_breaks: f64,
}

impl Default for Tier4Weights {
    fn default() -> Self {
        Self {
            inconsistent_terminology: 25.0,
            no_progress: 15.0,
            unsafe_default: 30.0,
            narrow_breaks: 20.0,
        }
    }
}

pub(super) fn tier4_score(m: &Tier4Metrics) -> f64 {
    tier4_score_w(m, &Tier4Weights::default())
}

fn tier4_score_w(m: &Tier4Metrics, w: &Tier4Weights) -> f64 {
    let mut score = 100.0;
    if !m.terminology_consistent {
        score -= w.inconsistent_terminology;
    }
    if !m.progress_visible {
        score -= w.no_progress;
    }
    if !m.default_safe {
        score -= w.unsafe_default;
    }
    if !m.narrow_options_survive {
        score -= w.narrow_breaks;
    }
    score.clamp(0.0, 100.0)
}

/// Extract just the human body prose from a rendered onboarding screen,
/// dropping the telemetry consent header, the ASCII logo art, and the Yes/No
/// pill row. Returns the kept prose lines.
pub(super) fn body_prose_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        // Telemetry consent boilerplate (fixed 3-line header).
        if lower.contains("anonymous usage")
            || lower.contains("no code, prompts")
            || lower.contains("opt out anytime")
        {
            continue;
        }
        // The Yes/No pill row is an interactive widget, not prose to "read".
        if t.contains(CANONICAL_YESNO_PILL) {
            continue;
        }
        // The Continue pill is likewise an interactive widget (a rounded button
        // drawn with half-circle end caps ◖ ◗), not prose. Strip it so its
        // glyphs aren't counted as load-bearing reading text.
        if t.contains('\u{25D6}') || t.contains('\u{25D7}') {
            continue;
        }
        // The import rows carry their own Yes/No pills (skipped above via
        // CANONICAL_YESNO_PILL); legacy circle/divider chrome is also dropped.
        if t.contains('●') || t.contains('○') || t.contains('│') {
            continue;
        }
        // The import-summary rows are prefixed with a decorative "✓ " marker.
        // The row TEXT is load-bearing (it names the detected login) but the
        // checkmark is pure decoration: strip the marker and keep the prose so
        // reading-load still counts it while the glyph is not treated as a
        // Unicode dependence.
        let t = t.strip_prefix("✓ ").unwrap_or(t);
        // ASCII logo art: lines dominated by non-alphabetic symbols.
        let alpha = t.chars().filter(|c| c.is_ascii_alphabetic()).count();
        let nonspace = t.chars().filter(|c| !c.is_whitespace()).count();
        if nonspace > 0 && (alpha as f64) / (nonspace as f64) < 0.5 {
            continue;
        }
        out.push(t.to_string());
    }
    out
}

/// Every user-facing welcome screen, rendered to text, for the Layer C probe.
pub(super) fn all_welcome_screen_texts() -> Vec<(&'static str, String)> {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;
    let now = std::time::Instant::now();
    let review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
        "OpenAI/Codex",
        "Codex auth.json",
    )])
    .unwrap();
    let phases: Vec<(&'static str, OnboardingPhase)> = vec![
        (
            "LoginOpenAi",
            OnboardingPhase::LoginOpenAi {
                choice: crate::tui::OnboardingLoginChoice::OpenAi,
            },
        ),
        (
            "Login{import}",
            OnboardingPhase::Login {
                import: Some(review),
            },
        ),
        ("Login{recovery}", OnboardingPhase::Login { import: None }),
        (
            "ContinuePrompt",
            OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: now,
            },
        ),
        ("Suggestions", OnboardingPhase::Suggestions),
    ];
    phases
        .into_iter()
        .map(|(label, phase)| {
            let app = app_in_phase(phase);
            (label, render_onboarding_text(&app, 80, 30))
        })
        .collect()
}
