// Purpose: Draw the welcome screen and the guided sign-in and continue phases.
// Invariants: Drawing changes no app state. The welcome body is chosen only by the active onboarding phase.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding/import_list.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding/pills.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding/serverless.rs
// └── external: ratatui [runtime]
//! First-run onboarding welcome screen.
//!
//! Rendered in place of the normal empty-state transcript when
//! `TuiState::onboarding_welcome_active()` is true (brand-new install /
//! unauthenticated / new user, or `/onboarding-preview`).
//!
//! Layout, top to bottom, vertically centered in the chat area:
//!   1. "Welcome to jcode onboarding" title.
//!   2. The login / getting-started prompt.

use super::dim_color;
use crate::tui::TuiState;
use crate::tui::color_support::rgb;
use ratatui::{prelude::*, widgets::Paragraph};

#[path = "ui_onboarding/import_list.rs"]
mod import_list;
#[path = "ui_onboarding/pills.rs"]
mod pills;
#[path = "ui_onboarding/serverless.rs"]
mod serverless;
use import_list::{import_summary_lines, import_two_column_lines};
use pills::{
    continue_pill_line, import_summary_pills_line, login_choice_pill_lines, lozenge_pill_spans,
    yes_no_pill_line,
};
use serverless::serverless_page_lines;

const GAP: u16 = 1;

/// Accent color for the welcome title.
fn welcome_accent() -> Color {
    rgb(138, 180, 248)
}

/// Welcome title line, rendered above the phase body.
fn welcome_title_line() -> Line<'static> {
    Line::from(Span::styled(
        "Welcome to jcode onboarding",
        Style::default()
            .fg(welcome_accent())
            .add_modifier(Modifier::BOLD),
    ))
    .alignment(Alignment::Center)
}

/// Short keyboard hint rendered on guided phases. Replaces
/// the old multi-line instruction prose: the interactive pills/rows already show
/// what is selectable, so a one-liner is enough.
fn keyboard_hint_line() -> Line<'static> {
    Line::from(Span::styled(
        "Use your keyboard to navigate.",
        Style::default().fg(dim_color()),
    ))
    .alignment(Alignment::Center)
}

/// The phase-specific body of the welcome screen (everything below the title and
/// keyboard hint), so this no longer emits the title itself.
fn welcome_body_lines(app: &dyn TuiState, width: u16) -> Vec<Line<'static>> {
    let align = Alignment::Center;
    let mut lines: Vec<Line<'static>> = Vec::new();

    use crate::tui::OnboardingWelcomeKind;
    match app.onboarding_welcome_kind() {
        OnboardingWelcomeKind::Login {
            import,
            importing,
            error,
            repair_agent_label,
        } => {
            match import {
                None if importing => {
                    // The user committed the import; it's running. Show progress
                    // instead of the manual-login recovery copy so we never tell
                    // the user to "log in again" right after they chose to import.
                    lines.push(
                        Line::from(Span::styled(
                            "Importing your logins…",
                            Style::default()
                                .fg(welcome_accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    lines.push(
                        Line::from(Span::styled(
                            "Hang tight, this only takes a moment.",
                            Style::default().fg(dim_color()),
                        ))
                        .alignment(align),
                    );
                }
                None if error.is_some() => {
                    // A prior import failed. Explain what happened and give a
                    // concrete, guaranteed next step (Enter opens the picker).
                    let reason = error.unwrap_or_default();
                    lines.push(
                        Line::from(Span::styled(
                            "We couldn't import those logins.",
                            Style::default()
                                .fg(rgb(240, 180, 120))
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    if !reason.is_empty() {
                        lines.push(
                            Line::from(Span::styled(reason, Style::default().fg(dim_color())))
                                .alignment(align),
                        );
                    }
                    lines.push(Line::from(""));
                    lines.push(
                        Line::from(Span::styled(
                            "No problem - you can log in directly.",
                            Style::default()
                                .fg(welcome_accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    lines.push(
                        Line::from(Span::styled(
                            "Press Enter to choose a provider (OpenAI, Anthropic, and more).",
                            Style::default().fg(dim_color()),
                        ))
                        .alignment(align),
                    );
                    // If we detected a coding agent the user recently used, offer
                    // to hand the fix to it (it can run jcode's auth-test and add
                    // the key non-interactively).
                    if let Some(agent) = repair_agent_label {
                        lines.push(
                            Line::from(Span::styled(
                                format!("Press H to have {agent} help fix this for you."),
                                Style::default().fg(welcome_accent()),
                            ))
                            .alignment(align),
                        );
                    }
                }
                None => {
                    lines.push(
                        Line::from(Span::styled(
                            "First, log in to get started.",
                            Style::default()
                                .fg(welcome_accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    lines.push(
                        Line::from(Span::styled(
                            "Press Enter to pick who to log in with (OpenAI, Anthropic, and more).",
                            Style::default().fg(dim_color()),
                        ))
                        .alignment(align),
                    );
                }
                Some(prompt) if !prompt.choosing => {
                    // Summary screen (default): show what we detected as a
                    // read-only checkmarked list, then land the user on a
                    // preselected "Continue" pill that imports everything.
                    // "Import less" opens the per-login list.
                    let found = prompt.rows.len();
                    lines.push(
                        Line::from(Span::styled(
                            format!(
                                "Choose how to get started. We found {found} existing login{}:",
                                if found == 1 { "" } else { "s" }
                            ),
                            Style::default()
                                .fg(welcome_accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    lines.push(Line::from(""));
                    lines.extend(import_summary_lines(&prompt));
                    lines.push(Line::from(""));
                    lines.push(import_summary_pills_line(prompt.continue_focused, align));
                }
                Some(prompt) => {
                    // Choose mode: a short "Import:" label, the Continue pill,
                    // then the per-login rows. The interactive pill + rows show
                    // what is selectable, so we drop the old instruction prose
                    // and countdown sentence to keep the screen uncluttered.
                    lines.push(
                        Line::from(Span::styled(
                            "Import:",
                            Style::default()
                                .fg(welcome_accent())
                                .add_modifier(Modifier::BOLD),
                        ))
                        .alignment(align),
                    );
                    lines.push(Line::from(""));

                    // Continue pill: arrowing up out of the first row (or down
                    // past the last) focuses it; Enter commits the import.
                    lines.push(continue_pill_line(prompt.continue_focused, align));
                    lines.push(Line::from(""));

                    // Per-login rows: each provider has a Yes/No choice, "Yes"
                    // (import) lit by default. Up/down move, Left/Right flip.
                    lines.extend(import_two_column_lines(&prompt));
                }
            }
            return lines;
        }
        OnboardingWelcomeKind::LoginOpenAi { choice } => {
            let prompt =
                match crate::tui::app::onboarding_flow::configured_enterprise_copilot_host() {
                    Some(host) => format!("Log in to GitHub Copilot on {host}?"),
                    None => "How would you like to log in?".to_string(),
                };
            lines.push(
                Line::from(Span::styled(
                    prompt,
                    Style::default()
                        .fg(welcome_accent())
                        .add_modifier(Modifier::BOLD),
                ))
                .alignment(align),
            );
            lines.push(Line::from(""));

            // Rounded lozenge pills for the 4 primary choices; selection is
            // carried by fill + BOLD so monochrome terminals stay legible.
            lines.extend(login_choice_pill_lines(choice, width, align));
            return lines;
        }
        OnboardingWelcomeKind::ContinuePrompt {
            cli_label,
            yes_highlighted,
            seconds_left,
        } => {
            lines.push(Line::from(""));
            lines.push(
                Line::from(Span::styled(
                    format!("Continue where you left off in {cli_label}?"),
                    Style::default()
                        .fg(welcome_accent())
                        .add_modifier(Modifier::BOLD),
                ))
                .alignment(align),
            );
            lines.push(Line::from(""));

            // Rounded Yes/No pills; selection shown visually so the hint stays
            // short. The countdown line below already explains the default.
            lines.push(yes_no_pill_line(yes_highlighted, align));
            lines.push(Line::from(""));
            lines.push(
                Line::from(Span::styled(
                    format!("Opens the resume menu automatically in {seconds_left}s…"),
                    Style::default().fg(dim_color()),
                ))
                .alignment(align),
            );
            return lines;
        }
        OnboardingWelcomeKind::Serverless(view) => {
            lines.extend(serverless_page_lines(&view, align));
            return lines;
        }
        OnboardingWelcomeKind::Suggestions => {}
    }

    let suggestions = app.suggestion_prompts();
    if !suggestions.is_empty() {
        lines.push(Line::from(""));
        for (i, (label, prompt)) in suggestions.iter().enumerate() {
            let is_login = prompt.starts_with('/');
            let spans = if is_login {
                vec![
                    Span::styled(
                        format!("{} ", label),
                        Style::default()
                            .fg(welcome_accent())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("(type {})", prompt),
                        Style::default().fg(dim_color()),
                    ),
                ]
            } else {
                vec![
                    Span::styled(
                        format!("[{}] ", i + 1),
                        Style::default().fg(welcome_accent()),
                    ),
                    Span::styled(label.clone(), Style::default().fg(rgb(200, 200, 200))),
                ]
            };
            lines.push(Line::from(spans).alignment(align));
        }
        if suggestions.len() > 1 {
            lines.push(Line::from(""));
            lines.push(
                Line::from(Span::styled(
                    format!("Press 1-{} or type anything to start", suggestions.len()),
                    Style::default().fg(dim_color()),
                ))
                .alignment(align),
            );
        }
    }

    lines
}

/// Draw the full onboarding welcome screen into `area`.
///
/// Vertical structure (top to bottom):
///   title, keyboard hint, gap, phase body.
pub(super) fn draw_onboarding_welcome(frame: &mut Frame, app: &dyn TuiState, area: Rect) {
    if area.width < 4 || area.height < 6 {
        // Too small for the full treatment: fall back to a minimal welcome.
        let mut lines = vec![welcome_title_line()];
        lines.extend(welcome_body_lines(app, area.width));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }

    let body = welcome_body_lines(app, area.width);
    let body_h = body.len() as u16;
    const TITLE_H: u16 = 1;
    const HINT_H: u16 = 1;

    // The title/hint block is dropped first when the area is short so the
    // phase body (the actionable part) always fits.
    let show_title_block = area.height > TITLE_H + HINT_H + body_h + GAP;

    let used = if show_title_block {
        TITLE_H + HINT_H + GAP + body_h
    } else {
        body_h
    };
    let pad_top = area.height.saturating_sub(used) / 2;

    let mut constraints = vec![Constraint::Length(pad_top)];
    if show_title_block {
        constraints.push(Constraint::Length(TITLE_H));
        constraints.push(Constraint::Length(HINT_H));
        constraints.push(Constraint::Length(GAP));
    }
    constraints.push(Constraint::Length(body_h));
    constraints.push(Constraint::Min(0));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    // chunks[0] = top pad, then optional title/hint/gap, then body.
    let mut idx = 1;
    if show_title_block {
        frame.render_widget(
            Paragraph::new(welcome_title_line()).alignment(Alignment::Center),
            chunks[idx],
        );
        frame.render_widget(
            Paragraph::new(keyboard_hint_line()).alignment(Alignment::Center),
            chunks[idx + 1],
        );
        idx += 3; // title, hint, gap
    }
    frame.render_widget(
        Paragraph::new(body).alignment(Alignment::Center),
        chunks[idx],
    );
}
