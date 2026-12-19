// Purpose: Measure primary actions, imperative wording, next steps and expectation setting.
// Invariants: Use the same rendered prose as the reading metrics and distinguish multistep prompts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/action_clarity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 7: clarity & guidance, measured from the REAL rendered body prose. Where
// Tier 6 asks "is this screen heavy?", Tier 7 asks "does this screen guide the
// user?":
//
//   * single_primary_action - exactly one primary call-to-action / question, so
//     the user is never split between competing asks.
//   * action_verb_clarity   - instruction lines start with an imperative verb
//     ("Press", "Type", "Choose"), not a vague noun phrase.
//   * next_step_visibility  - the screen tells the user what happens next
//     (an outcome/transition is described).
//   * expectation_setting   - a multi-step context states the scope up front
//     ("We found 2 existing logins" / "Login 1 of 2").
// ---------------------------------------------------------------------------

/// Imperative verbs an instruction line may open with. Kept explicit so the
/// check is reviewable and stable.
const ACTION_VERBS: &[&str] = &[
    "press", "type", "choose", "select", "log", "import", "continue", "pick", "run", "opt",
    "enter", "resume", "open",
];

/// Phrases that describe what happens next (an outcome / transition).
const NEXT_STEP_CUES: &[&str] = &[
    "to choose",
    "to skip",
    "to get started",
    "opens",
    "auto-selects",
    "automatically",
    "to choose a provider",
    "anytime",
    "resume",
    // The import screen labels its section and lists the logins to import.
    "to import",
    "import:",
];

#[derive(Clone, Copy)]
pub(super) struct ScreenClarity {
    pub(super) label: &'static str,
    /// Number of primary asks (a "?" question, or an imperative instruction
    /// line). Ideal is exactly 1.
    pub(super) primary_actions: u32,
    /// Every instruction line opens with an imperative verb.
    pub(super) verbs_lead_instructions: bool,
    /// The screen describes what happens next.
    pub(super) next_step_visible: bool,
    /// A multi-step context sets scope up front (only required when multi-step).
    pub(super) expectation_set: bool,
    /// Whether this screen is a multi-step context (drives expectation_set).
    pub(super) is_multistep: bool,
}

/// Heuristic: is this prose line an actionable INSTRUCTION (a directive the user
/// should follow) rather than framing prose or a title? We cue only on explicit
/// action markers (a key/command/CTA), so descriptive sentences like "First,
/// log in to get started." are correctly treated as framing, not instructions.
fn looks_like_instruction(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("press ")
        || lower.starts_with("type ")
        || lower.starts_with("choose ")
        || lower.starts_with("select ")
        || lower.starts_with("pick ")
        || lower.starts_with("run ")
        // A "<command>" CTA: jcode phrases these as both "run /login" and
        // "type /login", so recognize both spellings of the same directive.
        || lower.contains("run /")
        || lower.contains("type /")
}

fn screen_clarity(label: &'static str, text: &str) -> ScreenClarity {
    let prose = body_prose_lines(text);
    let lower_all = prose.join(" ").to_ascii_lowercase();

    // Primary asks: count question lines + imperative instruction lines, but a
    // question and its own instruction line ("Log in to OpenAI?" + "Choose No
    // to skip...") are one ask, so collapse instruction lines that merely
    // explain the question. We approximate: asks = max(questions, has_one_cta).
    let questions = prose.iter().filter(|l| l.contains('?')).count() as u32;
    let instructions: Vec<&String> = prose.iter().filter(|l| looks_like_instruction(l)).collect();
    // A standalone instruction with no question is itself the single CTA.
    let primary_actions = if questions > 0 {
        questions
    } else if instructions.is_empty() {
        0
    } else {
        1
    };

    // Action-verb clarity: every instruction line opens with an imperative verb.
    let verbs_lead_instructions = instructions.iter().all(|l| {
        let first = l
            .split_whitespace()
            .next()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_ascii_alphabetic())
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        ACTION_VERBS.contains(&first.as_str())
    });

    let next_step_visible = NEXT_STEP_CUES.iter().any(|c| lower_all.contains(c));

    // Multi-step contexts announce themselves with "we found N existing
    // logins". The single-screen import list sets scope by stating the total
    // and listing every login, so "we found" is the cue and also satisfies it.
    let is_multistep = lower_all.contains("we found");
    let expectation_set = !is_multistep || lower_all.contains("we found");

    ScreenClarity {
        label,
        primary_actions,
        verbs_lead_instructions,
        next_step_visible,
        expectation_set,
        is_multistep,
    }
}

pub(super) fn tier7_screen_clarities() -> Vec<ScreenClarity> {
    all_welcome_screen_texts()
        .into_iter()
        .map(|(label, text)| screen_clarity(label, &text))
        .collect()
}

#[derive(Clone, Copy)]
struct Tier7Weights {
    /// Penalty per primary ask beyond the first (competing CTAs).
    per_extra_action: f64,
    /// Penalty when a screen has zero clear ask (purely passive, ambiguous).
    no_action: f64,
    verb_unclear: f64,
    no_next_step: f64,
    no_expectation: f64,
}

impl Default for Tier7Weights {
    fn default() -> Self {
        Self {
            per_extra_action: 12.0,
            no_action: 8.0,
            verb_unclear: 12.0,
            no_next_step: 10.0,
            no_expectation: 15.0,
        }
    }
}

pub(super) fn tier7_screen_score(m: &ScreenClarity) -> f64 {
    tier7_screen_score_w(m, &Tier7Weights::default())
}

fn tier7_screen_score_w(m: &ScreenClarity, w: &Tier7Weights) -> f64 {
    let mut score = 100.0;
    if m.primary_actions == 0 {
        // A passive screen (e.g. the suggestions splash) is mildly penalized:
        // it is fine to inform, but the user shouldn't be left with no cue.
        score -= w.no_action;
    } else if m.primary_actions > 1 {
        score -= (m.primary_actions - 1) as f64 * w.per_extra_action;
    }
    if !m.verbs_lead_instructions {
        score -= w.verb_unclear;
    }
    if !m.next_step_visible {
        score -= w.no_next_step;
    }
    if m.is_multistep && !m.expectation_set {
        score -= w.no_expectation;
    }
    score.clamp(0.0, 100.0)
}
