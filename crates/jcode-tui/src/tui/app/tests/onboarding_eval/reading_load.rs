// Purpose: Estimate reading grade, simultaneous options, jargon and questions in welcome prose.
// Invariants: Count concept groups once per screen and penalize excess load above each threshold.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/reading_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 6: cognitive load per screen (Hick's law + reading burden), measured
// from the REAL rendered body prose. We first strip the fixed chrome (the
// telemetry consent header, the ASCII logo, and the movement key-hint line) so
// the analysis sees only the human sentences the user must actually read:
//
//   * reading_grade_level   - Flesch-Kincaid grade estimate (syllable-based).
//   * options_per_screen     - simultaneous choices (Hick's law).
//   * jargon_density         - unexplained technical terms per 100 words.
//   * new_concepts_per_screen- distinct domain concepts named on the screen.
//   * number_of_questions    - interrogatives the user must resolve.
//   * negation_count         - confusing "don't / not / never" phrasing.
// ---------------------------------------------------------------------------

/// Rough syllable count for an English word (vowel-group heuristic with a
/// silent-e adjustment). Good enough for a Flesch-Kincaid grade estimate.
fn syllables(word: &str) -> u32 {
    let w: String = word
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    if w.is_empty() {
        return 0;
    }
    let vowels = ['a', 'e', 'i', 'o', 'u', 'y'];
    let mut count = 0u32;
    let mut prev_vowel = false;
    for c in w.chars() {
        let is_v = vowels.contains(&c);
        if is_v && !prev_vowel {
            count += 1;
        }
        prev_vowel = is_v;
    }
    // Silent trailing 'e'.
    if w.ends_with('e') && count > 1 {
        count -= 1;
    }
    count.max(1)
}

/// A small, explicit jargon lexicon: technical terms a brand-new user may not
/// know without explanation. Kept deliberately short and reviewable.
const JARGON_TERMS: &[&str] = &[
    "oauth",
    "api",
    "endpoint",
    "token",
    "cli",
    "env",
    "provider",
    "transcript",
];

/// Domain "concepts" the onboarding introduces, grouped by synonym so a single
/// idea phrased two ways counts ONCE. The login concept in particular surfaces
/// as both the prose verb "log in" and the `/login` command on the same screen;
/// charging the user for two "new concepts" there double-counts one idea (the
/// same class of inflation the Tier 3 donut fix removed). Used to count how many
/// distinct new ideas a single screen puts in front of the user.
const CONCEPT_GROUPS: &[&[&str]] = &[
    &["login", "log in"],
    &["provider"],
    &["import"],
    &["session"],
    &["model"],
    &["resume"],
    &["telemetry"],
    &["onboarding"],
    &["openai"],
    &["codex"],
    &["claude"],
];

#[derive(Clone, Copy)]
pub(super) struct ScreenLoad {
    pub(super) label: &'static str,
    pub(super) grade_level: f64,
    pub(super) options: u32,
    pub(super) jargon_per_100w: f64,
    pub(super) new_concepts: u32,
    pub(super) questions: u32,
    pub(super) negations: u32,
}

fn screen_load(label: &'static str, text: &str) -> ScreenLoad {
    let prose = body_prose_lines(text);
    let joined = prose.join(" ");
    let lower = joined.to_ascii_lowercase();
    let words: Vec<&str> = joined.split_whitespace().collect();
    let word_count = words.len().max(1) as f64;
    let sentence_count = joined
        .chars()
        .filter(|c| *c == '.' || *c == '?' || *c == '!')
        .count()
        .max(1) as f64;
    let syllable_total: u32 = words.iter().map(|w| syllables(w)).sum();

    // Flesch-Kincaid grade level.
    let grade_level =
        0.39 * (word_count / sentence_count) + 11.8 * (syllable_total as f64 / word_count) - 15.59;

    // Options (Hick's law): the Yes/No selector exposes 2 choices; other screens
    // are 0 (informational) or measured from a list.
    let options = if lower.contains("yes") && lower.contains("no") {
        2
    } else {
        0
    };

    let jargon_hits: u32 = JARGON_TERMS
        .iter()
        .map(|t| lower.matches(t).count() as u32)
        .sum();
    let jargon_per_100w = (jargon_hits as f64) / word_count * 100.0;

    // Count each distinct concept GROUP at most once, so "log in" + "/login"
    // (one idea, two spellings) is a single new concept, not two.
    let new_concepts = CONCEPT_GROUPS
        .iter()
        .filter(|group| group.iter().any(|term| lower.contains(*term)))
        .count() as u32;

    let questions = joined.matches('?').count() as u32;

    // Negations in prose (the literal "No" option is chrome, excluded by only
    // counting whole negation words inside sentences).
    let negations = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| {
            matches!(
                *w,
                "not" | "dont" | "don" | "never" | "cant" | "cannot" | "wont"
            )
        })
        .count() as u32;

    ScreenLoad {
        label,
        grade_level,
        options,
        jargon_per_100w,
        new_concepts,
        questions,
        negations,
    }
}

/// The real screens analyzed for cognitive load (same set Tier 3 scores).
pub(super) fn tier6_screen_loads() -> Vec<ScreenLoad> {
    all_welcome_screen_texts()
        .into_iter()
        .map(|(label, text)| screen_load(label, &text))
        .collect()
}

/// Tunable Tier 6 weights for the meta sensitivity analysis. Thresholds are the
/// "comfortable" ceilings; only the excess past them is penalized.
#[derive(Clone, Copy)]
struct Tier6Weights {
    grade_budget: f64,
    per_excess_grade: f64,
    option_budget: u32,
    per_excess_option: f64,
    per_jargon_per_100w: f64,
    concept_budget: u32,
    per_excess_concept: f64,
    per_question_over_one: f64,
    per_negation: f64,
}

impl Default for Tier6Weights {
    fn default() -> Self {
        Self {
            // Grade 9 is a reasonable ceiling for setup copy.
            grade_budget: 9.0,
            per_excess_grade: 4.0,
            // Two options (Yes/No) is fine; more starts to tax the user.
            option_budget: 2,
            per_excess_option: 6.0,
            per_jargon_per_100w: 1.5,
            // A screen can name a few concepts before it feels dense.
            concept_budget: 3,
            per_excess_concept: 5.0,
            // One question per screen is ideal; extra questions compound load.
            per_question_over_one: 8.0,
            per_negation: 4.0,
        }
    }
}

/// Per-screen cognitive-load score, 0..=100.
pub(super) fn tier6_screen_score(m: &ScreenLoad) -> f64 {
    tier6_screen_score_w(m, &Tier6Weights::default())
}

fn tier6_screen_score_w(m: &ScreenLoad, w: &Tier6Weights) -> f64 {
    let mut score = 100.0;
    if m.grade_level > w.grade_budget {
        score -= (m.grade_level - w.grade_budget) * w.per_excess_grade;
    }
    if m.options > w.option_budget {
        score -= (m.options - w.option_budget) as f64 * w.per_excess_option;
    }
    score -= m.jargon_per_100w * w.per_jargon_per_100w;
    if m.new_concepts > w.concept_budget {
        score -= (m.new_concepts - w.concept_budget) as f64 * w.per_excess_concept;
    }
    if m.questions > 1 {
        score -= (m.questions - 1) as f64 * w.per_question_over_one;
    }
    score -= (m.negations as f64) * w.per_negation;
    score.clamp(0.0, 100.0)
}
