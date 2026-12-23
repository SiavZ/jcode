// Purpose: Collect the overscroll facts from the app state and draw or preview the status row.
// Invariants: The preview uses the same fact collection and fitting as the drawn row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/overscroll_status.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_facts.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui/src/tui/ui_input/serverless_badge.rs
// └── external: ratatui [runtime]
use super::super::TuiState;
#[cfg(test)]
use super::super::dim_color;
use super::overscroll_facts::{
    overscroll_account_remaining, overscroll_auth_label, overscroll_context_usage, overscroll_cost,
    overscroll_directory_transition, overscroll_git_branch, overscroll_git_info,
    overscroll_is_placeholder, overscroll_provider, overscroll_serving_auth,
    overscroll_short_reasoning,
};
use super::overscroll_layout::{OverscrollFacts, overscroll_fit_facts};
use super::serverless_badge;
use crate::tui::session_facts;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

/// Draw the session status line, pinned directly below the input. Shows the
/// directory, branch, git status, context usage, access method, provider, and
/// model, compacting facts step by step as the terminal narrows.
pub(in super::super) fn draw_overscroll_status(frame: &mut Frame, app: &dyn TuiState, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let data = app.info_widget_data();

    let (mut provider, model, method) = app.serving_route().map_or_else(
        || {
            let provider = data
                .provider_name
                .clone()
                .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("remote"))
                .unwrap_or_else(|| app.provider_name());
            let model = data
                .model
                .clone()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| app.provider_model());
            (provider, model, None)
        },
        |(provider, model, method)| (provider.to_owned(), model.to_owned(), method),
    );
    if provider.eq_ignore_ascii_case("openrouter")
        && let Some(upstream) = app.upstream_provider()
        && !upstream.trim().is_empty()
        && upstream.len() <= 96
        && !upstream.chars().any(char::is_control)
        && !provider.eq_ignore_ascii_case(&upstream)
    {
        provider = format!("OpenRouter/{upstream}");
    }
    let (machine, serverless) = serverless_badge::split_machine(app.remote_machine());
    let facts = OverscrollFacts {
        machine,
        dir: overscroll_directory_transition(
            data.original_working_dir.as_deref(),
            app.working_dir().as_deref(),
        ),
        branch: overscroll_git_branch(&data),
        git: overscroll_git_info(&data).cloned(),
        context: overscroll_context_usage(&data),
        cost: overscroll_cost(&data),
        account_remaining: overscroll_account_remaining(&data),
        auth: method
            .map(overscroll_serving_auth)
            .or_else(|| overscroll_auth_label(data.auth_method)),
        provider: overscroll_provider(&provider, &model),
        model: (!model.is_empty() && !overscroll_is_placeholder(&model))
            .then(|| session_facts::pretty_model(&model)),
        effort: data
            .reasoning_effort
            .as_deref()
            .and_then(overscroll_short_reasoning)
            .map(str::to_string),
        account: data
            .window_account
            .as_ref()
            .map(|account| account.display()),
    };

    let alignment = if app.centered_mode() {
        Alignment::Center
    } else {
        Alignment::Right
    };
    let area = match serverless {
        Some(label) => serverless_badge::render(frame, &label, area, facts.route_width()),
        None => area,
    };
    let (spans, _) = overscroll_fit_facts(&facts, area.width as usize);
    if spans.is_empty() {
        return;
    }
    let line = Line::from(spans).alignment(alignment);
    frame.render_widget(Paragraph::new(line), area);
}

/// Render only the supplied session facts. Unlike the live adapter this never
/// falls back to the current App, process directory, SSH host or credentials.
#[cfg(test)]
pub(crate) fn preview_overscroll_line(
    data: &crate::tui::info_widget::InfoWidgetData,
    width: u16,
) -> Line<'static> {
    preview_overscroll_line_for_host(data, width, None)
}

/// The host belongs to the selected preview, never the attached live session.
#[cfg(test)]
pub(crate) fn preview_overscroll_line_for_host(
    data: &crate::tui::info_widget::InfoWidgetData,
    width: u16,
    host: Option<&str>,
) -> Line<'static> {
    let facts = OverscrollFacts {
        account: None,
        machine: host
            .filter(|host| !host.trim().is_empty())
            .map(str::to_owned),
        dir: overscroll_directory_transition(
            data.original_working_dir.as_deref(),
            data.working_dir.as_deref(),
        ),
        branch: overscroll_git_branch(data),
        git: overscroll_git_info(data).cloned(),
        context: overscroll_context_usage(data),
        cost: overscroll_cost(data),
        account_remaining: overscroll_account_remaining(data),
        auth: overscroll_auth_label(data.auth_method),
        provider: overscroll_provider(
            data.provider_name.as_deref().unwrap_or_default(),
            data.model.as_deref().unwrap_or_default(),
        ),
        model: data
            .model
            .as_ref()
            .filter(|name| !name.is_empty() && !overscroll_is_placeholder(name))
            .map(|name| session_facts::pretty_model(name)),
        effort: data
            .reasoning_effort
            .as_deref()
            .and_then(overscroll_short_reasoning)
            .map(str::to_string),
    };
    let label = if data.historical_context {
        "saved · "
    } else {
        ""
    };
    let label_width = unicode_width::UnicodeWidthStr::width(label);
    let mut spans = overscroll_fit_facts(&facts, (width as usize).saturating_sub(label_width)).0;
    if !label.is_empty() && width as usize > label_width {
        spans.insert(0, Span::styled(label, Style::default().fg(dim_color())));
    }
    Line::from(spans).alignment(Alignment::Right)
}
