// Purpose: Check prose glyphs, selection styling and the order of instructions and actions.
// Invariants: Compare rendered selection attributes independently of color and exclude decorative glyphs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: ratatui [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_eval/accessibility.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/monotonicity.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_eval/scorecard.rs
use super::*;

// ---------------------------------------------------------------------------
// Tier 10: accessibility & robustness. We can't run a real screen reader or
// measure contrast offline, but we CAN check three properties of the REAL
// rendered buffer that gate basic accessibility:
//
//   * no_unicode_dependence - the readable prose is plain ASCII, so the flow is
//     legible on a terminal/font without emoji or box-drawing glyphs. The logo
//     is decorative (already stripped by body_prose_lines); load-bearing copy
//     must not depend on a Unicode glyph.
//   * color_independence    - the selected option is distinguished by a NON-color
//     video attribute (REVERSED/BOLD/UNDERLINE), not hue alone, so it survives
//     monochrome terminals and color-blind users. Verified by diffing the real
//     buffer cells between the two highlight states.
//   * screen_reader_order   - reading order is logical top-to-bottom: the
//     explanatory prose precedes the action row on every interactive screen, so
//     a linear reader hears "what this is" before "what to press".
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(super) struct Tier10Metrics {
    /// Max count of non-ASCII chars found in load-bearing prose on any screen
    /// (0 = fully legible without special glyphs).
    pub(super) max_nonascii_prose_chars: u32,
    /// The selected option differs from the unselected one by a non-color video
    /// attribute on every interactive screen.
    pub(super) color_independent_selection: bool,
    /// On every interactive screen the action/options row appears below the
    /// explanatory prose (logical linear reading order).
    pub(super) logical_reading_order: bool,
}

pub(super) fn tier10_metrics() -> Tier10Metrics {
    // ---- no_unicode_dependence: scan the readable prose of each welcome screen
    // for glyphs a basic terminal/font can't render. The concern (per the
    // taxonomy) is emoji / box-drawing / private-use symbols, NOT graceful
    // typographic punctuation: an ellipsis or curly quote degrades cleanly and
    // is universally available, so it is whitelisted.
    let max_nonascii_prose_chars = all_welcome_screen_texts()
        .iter()
        .map(|(_, text)| {
            body_prose_lines(text)
                .iter()
                .flat_map(|l| l.chars())
                .filter(|c| is_unicode_dependence_char(*c))
                .count() as u32
        })
        .max()
        .unwrap_or(0);

    // ---- color_independence: the highlighted option must carry a non-color
    // attribute the unselected one lacks. Drive the real renderer in both
    // highlight states and diff the buffer.
    let color_independent_selection = selection_uses_noncolor_attribute();

    // ---- screen_reader_order: on the LoginOpenAi screen, the explanatory prose
    // ("Welcome", "log in to get started") must precede the Yes/No action row.
    let logical_reading_order = action_row_follows_prose();

    Tier10Metrics {
        max_nonascii_prose_chars,
        color_independent_selection,
        logical_reading_order,
    }
}

/// Whether a char represents a real Unicode *dependence* (emoji, box-drawing,
/// arrows, private-use, etc.) versus a graceful typographic glyph that any
/// terminal renders. Returns false for ASCII and for whitelisted punctuation.
fn is_unicode_dependence_char(c: char) -> bool {
    if c.is_ascii() {
        return false;
    }
    // Graceful typographic punctuation that degrades cleanly everywhere.
    const GRACEFUL: &[char] = &[
        '\u{2026}', // … ellipsis
        '\u{2018}', '\u{2019}', // ' ' curly single quotes
        '\u{201C}', '\u{201D}', // " " curly double quotes
        '\u{2013}', '\u{2014}', // – — en/em dash
        '\u{00A0}', // non-breaking space
    ];
    !GRACEFUL.contains(&c)
}

/// Render the LoginOpenAi 4-choice screen in different highlight states and
/// confirm the selected cell differs from unselected cells by a NON-color video
/// attribute (reverse/bold/underline), not just by foreground/background color.
fn selection_uses_noncolor_attribute() -> bool {
    use crate::tui::OnboardingLoginChoice;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;

    fn render_modifiers_on_choice_row(
        choice: OnboardingLoginChoice,
    ) -> Option<(Modifier, Modifier)> {
        let app = app_in_phase(OnboardingPhase::LoginOpenAi { choice });
        let backend = TestBackend::new(80, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                crate::tui::ui::draw_onboarding_welcome_for_tests(frame, &app, area);
            })
            .ok()?;
        let buf = terminal.backend().buffer().clone();
        for y in 0..30u16 {
            let cells: Vec<String> = (0..80u16)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect();
            let line: String = cells.concat();
            let lt = line.to_ascii_lowercase();
            if lt.contains("openai") && lt.contains("claude") && lt.contains("skip") {
                let find_seq = |needle: &[&str]| -> Option<usize> {
                    (0..cells.len()).find(|&i| {
                        needle
                            .iter()
                            .enumerate()
                            .all(|(k, ch)| cells.get(i + k).map(|c| c == ch).unwrap_or(false))
                    })
                };
                let mut openai_mod = Modifier::empty();
                let mut skip_mod = Modifier::empty();
                if let Some(i) = find_seq(&["O", "p", "e", "n", "A", "I"]) {
                    openai_mod = buf[(i as u16, y)].modifier;
                }
                if let Some(i) = find_seq(&["S", "k", "i", "p"]) {
                    skip_mod = buf[(i as u16, y)].modifier;
                }
                return Some((openai_mod, skip_mod));
            }
        }
        None
    }

    let noncolor = Modifier::REVERSED | Modifier::BOLD | Modifier::UNDERLINED;
    let openai_hl = render_modifiers_on_choice_row(OnboardingLoginChoice::OpenAi);
    let skip_hl = render_modifiers_on_choice_row(OnboardingLoginChoice::Skip);
    match (openai_hl, skip_hl) {
        (Some((o1, s1)), Some((o2, s2))) => {
            let openai_distinct = (o1 & noncolor) != (s1 & noncolor);
            let skip_distinct = (s2 & noncolor) != (o2 & noncolor);
            openai_distinct && skip_distinct
        }
        _ => false,
    }
}

/// Confirm the explanatory prose precedes the action row on the LoginOpenAi
/// screen (logical top-to-bottom order for a linear/screen reader).
fn action_row_follows_prose() -> bool {
    let app = app_in_phase(OnboardingPhase::LoginOpenAi {
        choice: crate::tui::OnboardingLoginChoice::OpenAi,
    });
    let text = render_onboarding_text(&app, 80, 30);
    let lines: Vec<&str> = text.lines().collect();
    let prose_idx = lines.iter().position(|l| {
        let lc = l.to_ascii_lowercase();
        lc.contains("welcome to jcode") || lc.contains("log in")
    });
    let action_idx = lines.iter().position(|l| {
        let lc = l.to_ascii_lowercase();
        lc.contains("openai") && lc.contains("claude") && lc.contains("skip")
    });
    match (prose_idx, action_idx) {
        (Some(p), Some(a)) => p < a,
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct Tier10Weights {
    per_nonascii_prose_char: f64,
    color_dependent: f64,
    illogical_order: f64,
}

impl Default for Tier10Weights {
    fn default() -> Self {
        Self {
            per_nonascii_prose_char: 5.0,
            color_dependent: 40.0,
            illogical_order: 30.0,
        }
    }
}

pub(super) fn tier10_score(m: &Tier10Metrics) -> f64 {
    tier10_score_w(m, &Tier10Weights::default())
}

fn tier10_score_w(m: &Tier10Metrics, w: &Tier10Weights) -> f64 {
    let mut score = 100.0;
    score -= m.max_nonascii_prose_chars as f64 * w.per_nonascii_prose_char;
    if !m.color_independent_selection {
        score -= w.color_dependent;
    }
    if !m.logical_reading_order {
        score -= w.illogical_order;
    }
    score.clamp(0.0, 100.0)
}
