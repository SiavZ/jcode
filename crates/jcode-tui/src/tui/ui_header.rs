// Purpose: Declare the header modules and fit header rows to the terminal width.
// Invariants: Each logical header row stays one visual row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/changelog_borrow_tests.rs
// ├── crates/jcode-tui/src/tui/ui_header/changelog_box.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests.rs
// ├── crates/jcode-tui/src/tui/ui_header/model_names.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// ├── crates/jcode-tui/src/tui/ui_header/replay.rs
// ├── crates/jcode-tui/src/tui/ui_header/secondary.rs
// ├── crates/jcode-tui/src/tui/ui_header_helpers_01.rs
// └── crates/jcode-tui/src/tui/ui_status.rs
use super::box_utils::render_rounded_box;
#[cfg(test)]
use super::semver;
use super::{TuiState, dim_color};
use crate::auth::{AuthState, AuthStatus};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
#[path = "ui_header/account_router.rs"]
mod account_router;
#[path = "ui_header/replay.rs"]
mod replay;
pub(in crate::tui) use account_router::limits as startup_limits;
pub(in crate::tui) use account_router::poll_openai_key_budget;
#[cfg(test)]
pub(crate) use account_router::set_test_logins;

#[path = "ui_header/model_names.rs"]
mod model_names;
use model_names::header_model_display_name;
#[cfg(test)]
use model_names::{format_model_name, prettify_model_id};

#[path = "ui_header/provider_label.rs"]
mod provider_label;
use provider_label::{ActiveCredentialOverrides, auth_dot_color};
#[cfg(test)]
use provider_label::{auth_dot_char, header_provider_auth_tag};

#[path = "ui_header/persistent.rs"]
mod persistent;
#[cfg(test)]
use persistent::{build_persistent_header, compact_version_label, standalone_version_line};
use persistent::{
    build_persistent_header_with_auth, client_header_text, endpoint_line, model_header_line,
    model_is_placeholder, product_header_line,
};

#[path = "ui_header/secondary.rs"]
mod secondary;
use secondary::build_header_lines_with_auth;
pub(super) use secondary::inline_account_router_lines;
#[cfg(test)]
use secondary::{build_header_lines, router_provider_name};

#[path = "ui_header/changelog_box.rs"]
mod changelog_box;
pub(super) use changelog_box::build_updates_box_lines;
#[cfg(test)]
pub(crate) use changelog_box::{
    scoped_unseen_changelog_entries_override_for_tests,
    set_unseen_changelog_entries_override_for_tests,
};
#[cfg(test)]
use changelog_box::{
    unseen_changelog_entries, unseen_changelog_entries_override, with_unseen_changelog_entries,
};

/// UI chrome is single-line. Budget the same trailing cell as the transcript
/// preparer so even an exactly-full header cannot acquire a continuation row.
fn fit_header_lines(lines: Vec<Line<'static>>, width: u16) -> Vec<Line<'static>> {
    let budget = usize::from(width.saturating_sub(1));
    lines
        .into_iter()
        .map(|mut line| {
            for span in &mut line.spans {
                if span.content.chars().any(char::is_control) {
                    span.content = span
                        .content
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect::<String>()
                        .into();
                }
            }
            let mut fitted = jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, budget);
            fitted.style = line.style;
            fitted.alignment = line.alignment;
            fitted
        })
        .collect()
}

/// The persisted subset of the real header. Credentials, transport and binary
/// versions are deliberately omitted when the selected session does not own them.
#[cfg(test)]
pub(crate) fn build_preview_header(
    session: &crate::tui::session_picker::SessionInfo,
    width: u16,
) -> Vec<Line<'static>> {
    let mut lines = vec![product_header_line(session.is_canary, &[])];
    if let Some(server) = session.server_name.as_deref() {
        lines.push(Line::from(Span::styled(
            format!(
                "server: {}{}",
                capitalize(server),
                session
                    .server_icon
                    .as_deref()
                    .map(|icon| format!(" {icon}"))
                    .unwrap_or_default()
            ),
            Style::default().fg(dim_color()),
        )));
    }
    if !session.short_name.is_empty() {
        let icon = crate::id::session_icon(&session.short_name);
        lines.push(Line::from(Span::styled(
            client_header_text(&session.short_name, icon, None),
            Style::default().fg(dim_color()),
        )));
    }
    if let Some(model) = session.model.as_deref().filter(|model| !model.is_empty()) {
        let provider = session.provider_key.as_deref().unwrap_or("");
        let placeholder = model_is_placeholder(model);
        lines.push(model_header_line(
            &header_model_display_name(model, provider),
            if placeholder { "" } else { provider },
            None,
            width as usize,
            !placeholder,
        ));
    }
    // Resuming a local transcript runs in this client, so its version belongs
    // to the preview too. Historical daemon versions are not persisted.
    if session.server_name.is_none() {
        lines.push(standalone_version_line());
    }
    fit_header_lines(lines, width)
}

pub(super) use account_router::generation as account_router_generation;

pub(crate) fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

#[cfg(test)]
fn truncate_to_width(text: &str, width: usize) -> String {
    let char_count = text.chars().count();
    if char_count <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_string();
    }

    let mut truncated = text
        .chars()
        .take(width.saturating_sub(1))
        .collect::<String>();
    truncated.push('…');
    truncated
}

#[cfg(test)]
fn choose_header_candidate(width: usize, candidates: Vec<String>) -> String {
    let mut last_non_empty = String::new();
    for candidate in candidates
        .into_iter()
        .filter(|candidate| !candidate.trim().is_empty())
    {
        if candidate.chars().count() <= width {
            return candidate;
        }
        last_non_empty = candidate;
    }

    truncate_to_width(&last_non_empty, width)
}

#[cfg(test)]
fn semver_core() -> String {
    semver()
        .split('-')
        .next()
        .unwrap_or_else(semver)
        .to_string()
}

#[cfg(test)]
fn semver_minor() -> String {
    let core = semver_core();
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() >= 2 {
        format!("{}.{}", parts[0], parts[1])
    } else {
        core
    }
}

#[cfg(test)]
fn version_display_candidates() -> Vec<String> {
    let full = format!("jcode {}", semver());
    let core = format!("jcode {}", semver_core());
    let minor = format!("jcode {}", semver_minor());
    let shortest = semver_minor();
    vec![full, core, minor, shortest]
}

#[cfg(test)]
fn configured_auth_count(auth: &AuthStatus) -> usize {
    [
        auth.jcode,
        auth.anthropic.state,
        auth.openrouter,
        auth.azure,
        auth.openai,
        auth.cursor,
        auth.copilot,
        auth.gemini,
        auth.antigravity,
        auth.google,
    ]
    .into_iter()
    .filter(|state| *state != AuthState::NotConfigured)
    .count()
}

#[cfg(test)]
#[path = "ui_header/header_tests.rs"]
mod header_tests;

#[cfg(test)]
#[path = "ui_header/changelog_borrow_tests.rs"]
mod changelog_borrow_tests;

include!("ui_header_helpers_01.rs");
