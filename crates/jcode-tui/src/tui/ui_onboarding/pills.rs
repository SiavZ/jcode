// Purpose: Build the button rows for the onboarding choices.
// Invariants: Rounded caps are used only where the terminal supports them. The chosen button is always marked.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_onboarding/pills.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::welcome_accent;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Whether the terminal renders the U+25D6/U+25D7 half-circle pill caps as
/// clean full-cell semicircles. Kitty does; ghostty, Apple Terminal, and the
/// VS Code terminal draw them as small floating glyphs that break the capsule
/// illusion, so those fall back to half-block caps that render solidly
/// everywhere. Override with `JCODE_ROUNDED_PILLS=on|off`.
fn rounded_pill_caps_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        // Golden/eval tests assert the canonical rounded glyphs; keep test
        // renders deterministic regardless of the terminal running the tests.
        if cfg!(test) {
            return true;
        }
        if let Ok(raw) = jcode_env::var("JCODE_ROUNDED_PILLS") {
            match raw.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => return true,
                "0" | "false" | "no" | "off" => return false,
                _ => {}
            }
        }
        if let Ok(tp) = jcode_env::var("TERM_PROGRAM") {
            let tp = tp.to_ascii_lowercase();
            if tp == "ghostty" || tp == "apple_terminal" || tp == "vscode" {
                return false;
            }
        }
        if jcode_env::var("GHOSTTY_RESOURCES_DIR").is_ok()
            || jcode_env::var("GHOSTTY_BIN_DIR").is_ok()
        {
            return false;
        }
        if let Ok(term) = jcode_env::var("TERM")
            && term.to_ascii_lowercase().contains("ghostty")
        {
            return false;
        }
        true
    })
}

/// Build one rounded "lozenge" pill: half-circle end caps (`◖` / `◗`) around a
/// padded label. Both states are solid capsules; the selected pill has a bright
/// accent fill + BOLD label, the unselected one a muted dark-gray fill with no
/// bold. The BOLD-vs-not-bold contrast is a non-color attribute, so the
/// selection survives on monochrome terminals (Tier 10 color-independence).
pub(super) fn lozenge_pill_spans(label: &str, filled: bool) -> Vec<Span<'static>> {
    // Both states are solid capsules (the ◖/◗ caps are filled half-circles, so a
    // "hollow" outline reads as stray half-moons). The selected pill uses the
    // bright accent fill + BOLD label; the unselected one a muted dark-gray fill
    // with no bold. The BOLD-vs-not contrast is a non-color attribute, so the
    // selection survives on monochrome terminals (Tier 10 color-independence).
    let (fill, text_fg, bold) = if filled {
        (welcome_accent(), rgb(20, 24, 32), true)
    } else {
        (rgb(58, 62, 70), rgb(170, 174, 182), false)
    };

    let cap = Style::default().fg(fill);
    let mut body = Style::default().fg(text_fg).bg(fill);
    if bold {
        body = body.add_modifier(Modifier::BOLD);
    }
    // Half-circle caps where they render well; half-block caps (`▐` / `▌`)
    // elsewhere. Half blocks are part of the universally-supported block
    // elements range, so the capsule stays a solid, aligned shape in every
    // terminal font (the corners are square, but nothing floats or clips).
    let (left_cap, right_cap) = if rounded_pill_caps_supported() {
        ("\u{25D6}", "\u{25D7}")
    } else {
        ("\u{2590}", "\u{258C}")
    };
    vec![
        Span::styled(left_cap, cap),
        Span::styled(format!(" {label} "), body),
        Span::styled(right_cap, cap),
    ]
}

/// Build the Yes/No selector as a pair of rounded lozenge pills. The selected
/// option is a bright filled pill; the other is a muted dark capsule. The shape
/// and fill carry the selection visually so no instruction sentence is needed.
pub(super) fn yes_no_pill_line(yes_highlighted: bool, align: Alignment) -> Line<'static> {
    let mut spans = Vec::new();
    spans.extend(lozenge_pill_spans("Yes", yes_highlighted));
    spans.push(Span::raw("   "));
    spans.extend(lozenge_pill_spans("No", !yes_highlighted));
    Line::from(spans).alignment(align)
}

/// Build the 4-option first-run login choice pills (OpenAI, Claude, API key,
/// Skip). Fits on a single row at 46+ columns and gracefully stacks into two
/// balanced rows on narrower terminals so pills never clip or wrap mid-cap.
pub(super) fn login_choice_pill_lines(
    selected: crate::tui::OnboardingLoginChoice,
    width: u16,
    align: Alignment,
) -> Vec<Line<'static>> {
    use crate::tui::OnboardingLoginChoice as Choice;
    if width >= 46 {
        let mut spans = Vec::new();
        for (i, option) in Choice::ALL.into_iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw("  "));
            }
            spans.extend(lozenge_pill_spans(option.label(), option == selected));
        }
        vec![Line::from(spans).alignment(align)]
    } else {
        let mut top = Vec::new();
        top.extend(lozenge_pill_spans(
            Choice::OpenAi.label(),
            selected == Choice::OpenAi,
        ));
        top.push(Span::raw("  "));
        top.extend(lozenge_pill_spans(
            Choice::Claude.label(),
            selected == Choice::Claude,
        ));
        let mut bottom = Vec::new();
        bottom.extend(lozenge_pill_spans(
            Choice::ApiKey.label(),
            selected == Choice::ApiKey,
        ));
        bottom.push(Span::raw("  "));
        bottom.extend(lozenge_pill_spans(
            Choice::Skip.label(),
            selected == Choice::Skip,
        ));
        vec![
            Line::from(top).alignment(align),
            Line::from(bottom).alignment(align),
        ]
    }
}

/// A rounded "Continue" pill button. Rendered above the import list so the user
/// can reach the commit action just by arrowing up out of the rows (no need to
/// read a "Press Enter" instruction). Uses the same lozenge style as the Yes/No
/// pills: a filled accent capsule when `focused`, a hollow outline otherwise.
pub(super) fn continue_pill_line(focused: bool, align: Alignment) -> Line<'static> {
    Line::from(lozenge_pill_spans("Continue", focused)).alignment(align)
}

/// Import all detected logins or open the per-login selection list.
pub(super) fn import_summary_pills_line(continue_focused: bool, align: Alignment) -> Line<'static> {
    let mut spans = lozenge_pill_spans("Continue", continue_focused);
    spans.push(Span::raw("   "));
    spans.extend(lozenge_pill_spans("Import less", !continue_focused));
    Line::from(spans).alignment(align)
}
