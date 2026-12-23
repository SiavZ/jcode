// Purpose: Build the onboarding page for running without a server account.
// Invariants: Rows are cut to the available display cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_onboarding/serverless.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding/pills.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
use super::super::dim_color;
use super::{lozenge_pill_spans, welcome_accent};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// The serverless runtime page: what it is, the free hours, and how to create
/// the Jcode account (detected email, another email, or Google).
pub(super) fn serverless_page_lines(
    view: &crate::tui::ServerlessView,
    align: Alignment,
) -> Vec<Line<'static>> {
    use crate::tui::ServerlessViewStep as Step;
    let accent = Style::default()
        .fg(welcome_accent())
        .add_modifier(Modifier::BOLD);
    let dim = Style::default().fg(dim_color());
    let text = |s: String, style: Style| Line::from(Span::styled(s, style)).alignment(align);
    let mut lines = vec![
        Line::from(""),
        text("Serverless Jcode runtime".into(), accent),
        text(
            "Sessions keep running in the cloud, even when your laptop sleeps.".into(),
            dim,
        ),
        text("Tools still run on this computer by default.".into(), dim),
        Line::from(""),
        text(
            "The serverless runtime is free.".to_string(),
            Style::default().fg(rgb(120, 200, 140)),
        ),
        text("Local sessions remain unrestricted.".into(), dim),
        Line::from(""),
    ];
    match &view.step {
        Step::Choose => {
            lines.push(text("Create your free account with:".into(), accent));
            lines.push(Line::from(""));
            // Lay the options out as one aligned column: pills share a width
            // and captions are padded to a shared width, so every centered
            // row starts at the same column. Long captions are truncated.
            use unicode_width::UnicodeWidthStr;
            const MAX_CAPTION: usize = 36;
            let captions: Vec<String> = view
                .options
                .iter()
                .map(|(_, c, _)| truncate_cells(c, MAX_CAPTION))
                .collect();
            let label_w = view
                .options
                .iter()
                .map(|(l, _, _)| l.width())
                .max()
                .unwrap_or(0);
            let caption_w = captions.iter().map(|c| c.width()).max().unwrap_or(0);
            for (i, (label, _, is_skip)) in view.options.iter().enumerate() {
                let focused = i == view.cursor;
                let caption = &captions[i];
                let padded = format!("{label}{}", " ".repeat(label_w - label.width()));
                let mut spans = lozenge_pill_spans(&padded, focused);
                if caption_w > 0 {
                    spans.push(Span::styled(
                        format!("  {caption}{}", " ".repeat(caption_w - caption.width())),
                        dim,
                    ));
                }
                if *is_skip && i > 0 {
                    lines.push(Line::from(""));
                }
                lines.push(Line::from(spans).alignment(align));
            }
        }
        Step::EnterEmail => {
            lines.push(text("Your email:".into(), accent));
            lines.push(text(format!("{}▏", view.input), Style::default()));
            lines.push(Line::from(""));
            lines.push(text(
                "Enter to send a sign-in code · Esc to go back".into(),
                dim,
            ));
        }
        Step::EnterCode { email } => {
            lines.push(text(format!("We sent a 6-digit code to {email}"), accent));
            let mut code: String = view.input.clone();
            while code.chars().count() < 6 {
                code.push('_');
            }
            let spaced: String = code
                .chars()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(text(spaced, Style::default().add_modifier(Modifier::BOLD)));
            lines.push(Line::from(""));
            lines.push(text("Type the code · Esc to go back".into(), dim));
        }
        Step::Browser => {
            lines.push(text("Continue with Google in your browser…".into(), accent));
            lines.push(text("Esc to go back".into(), dim));
        }
    }
    if view.busy {
        lines.push(text("Working…".into(), dim));
    }
    if let Some(error) = &view.error {
        lines.push(Line::from(""));
        lines.push(text(error.clone(), Style::default().fg(rgb(230, 120, 120))));
    }
    if matches!(view.step, Step::Choose) {
        lines.push(Line::from(""));
        lines.push(text("Enter to choose".into(), dim));
    }
    lines
}

/// Truncate to `max` display cells, ending with an ellipsis when cut.
fn truncate_cells(s: &str, max: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod serverless_allowance_tests {
    use super::*;

    #[test]
    fn serverless_onboarding_scopes_monthly_allowance_to_serverless_sessions() {
        let view = crate::tui::ServerlessView {
            step: crate::tui::ServerlessViewStep::Choose,
            options: Vec::new(),
            cursor: 0,
            input: String::new(),
            busy: false,
            error: None,
            free_hours: 50,
        };
        let rendered = serverless_page_lines(&view, Alignment::Left)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("The serverless runtime is free."));
        assert!(!rendered.contains("hours"));
        assert!(rendered.contains("Local sessions remain unrestricted."));
        assert!(!rendered.to_lowercase().contains("token"));
    }
}
