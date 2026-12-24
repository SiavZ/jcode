//! Purpose: Lay out the dashboard frame, render the worker tabs and write plain text output.
//! Invariants: Zoom selects one panel. Text dumps render through the same frame and tab selection as the terminal.
//! Outbound module/file tree:
//! crates/jcode-serverless-tui/src/panels.rs
//! ├── crates/jcode-serverless-tui/src/history.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/panel.rs
//! ├── crates/jcode-serverless-tui/src/panels/runtime_panel.rs
//! ├── crates/jcode-serverless-tui/src/session_columns.rs
//! ├── crates/jcode-serverless-tui/src/widgets.rs
//! ├── external: anyhow [runtime]
//! ├── external: ratatui [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless-tui/src/panels.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests/refresh.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/runtime.rs
//! └── crates/jcode-serverless-tui/src/runtime/tests.rs
use super::*;

mod runtime_panel;
use runtime_panel::render_runtime;

/// Report visible spinners so static tables can sleep between data updates.
fn render_workers(
    frame: &mut Frame,
    area: Rect,
    view: &View,
    state: &DashboardState,
    viewport: &mut session_columns::Viewport,
) -> bool {
    let block = panel_block(Panel::Workers, view);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let w = inner.width as usize;
    let tab = view.tabs[Panel::Workers as usize];
    let focused = view.focus == Panel::Workers;
    let cursor = view.cursor[Panel::Workers as usize];

    let mut lines: Vec<Line<'static>> = Vec::new();
    let Some(snap) = &state.snapshot else {
        lines.push(fit_line(vec![s("No gateway telemetry yet.", MUTED)], w));
        frame.render_widget(Paragraph::new(lines), inner);
        return false;
    };

    let height = inner.height.saturating_sub(1) as usize;
    if tab == 6 {
        history::render(frame, inner, snap, &state.history, cursor, focused);
        return false;
    }
    if matches!(tab, 0 | 4 | 5) {
        use session_columns::SessionPage;
        let page = match tab {
            4 => SessionPage::Accounts,
            5 => SessionPage::Environments,
            _ => SessionPage::Activity,
        };
        return viewport.render(
            frame.buffer_mut(),
            inner,
            snap,
            page.view(cursor, focused, now_unix_s()),
            state.aws_host.as_ref(),
        );
    } else if tab == 1 {
        lines.push(fit_line(
            vec![bold(
                "STATUS  KIND         TENANT EMAIL             AGE     SESSION          TARGET",
                HEADER,
            )],
            w,
        ));
        if snap.connected_clients.is_empty() {
            lines.push(fit_line(vec![s("No clients connected.", MUTED)], w));
        } else {
            let selected = cursor.min(snap.connected_clients.len().saturating_sub(1));
            let first = (selected + 1).saturating_sub(height);
            for (idx, client) in snap
                .connected_clients
                .iter()
                .enumerate()
                .skip(first)
                .take(height)
            {
                let mut row: Spans = Vec::new();
                row.extend(pill("live ", Tone::Ok));
                let tenant_label = snap.email(&client.tenant_id);
                row.push(s(
                    format!(" {:<12}", clip_str(&client.kind, 12)),
                    INPUT_TINT,
                ));
                let age = tenant_age(snap, &client.tenant_id);
                let age_fg = session_columns::age_color(&age);
                row.push(s(format!(" {:<24}", clip_str(tenant_label, 24)), age_fg));
                row.push(s(format!(" {:<7}", age), age_fg));
                row.push(s(
                    format!(" {:<16} ", clip_str(&client.session_id, 16)),
                    ACCENT,
                ));
                row.push(s(client.detail.clone(), MUTED));
                let mut line = fit_line(row, w);
                if focused && idx == selected {
                    line = line.style(Style::default().bg(SELECTION));
                }
                lines.push(line);
            }
        }
    } else if tab == 2 {
        lines.push(fit_line(
            vec![bold(
                "STATUS  TENANT EMAIL             AGE     SESSION          WORKDIR",
                HEADER,
            )],
            w,
        ));
        if snap.active_workers.is_empty() {
            lines.push(fit_line(
                vec![s("No reverse-connected exec-workers attached.", MUTED)],
                w,
            ));
        } else {
            let selected = cursor.min(snap.active_workers.len().saturating_sub(1));
            let first = (selected + 1).saturating_sub(height);
            for (idx, worker) in snap
                .active_workers
                .iter()
                .enumerate()
                .skip(first)
                .take(height)
            {
                let mut row: Spans = Vec::new();
                row.extend(pill("live ", Tone::Ok));
                let tenant_label = snap.email(&worker.tenant_id);
                let age = tenant_age(snap, &worker.tenant_id);
                let age_fg = session_columns::age_color(&age);
                row.push(s(format!(" {:<24}", clip_str(tenant_label, 24)), age_fg));
                row.push(s(format!(" {:<7}", age), age_fg));
                row.push(s(
                    format!(" {:<16} ", clip_str(&worker.session_id, 16)),
                    ACCENT,
                ));
                row.push(match &worker.workdir {
                    Some(dir) => s(dir, HEADER),
                    None => s("-", MUTED),
                });
                let mut line = fit_line(row, w);
                if focused && idx == selected {
                    line = line.style(Style::default().bg(SELECTION));
                }
                lines.push(line);
            }
        }
    } else {
        lines.push(fit_line(
            vec![
                s("Unique tenants seen: ", MUTED),
                bold(snap.tenants_seen.to_string(), INK),
            ],
            w,
        ));
        lines.push(fit_line(
            vec![
                s("Total worker attaches: ", MUTED),
                bold(snap.total_worker_connections.to_string(), GOOD),
            ],
            w,
        ));
        lines.push(fit_line(
            vec![
                s("Auth rejections: ", MUTED),
                bold(
                    snap.auth_rejections.to_string(),
                    if snap.auth_rejections > 0 { WARN } else { GOOD },
                ),
            ],
            w,
        ));
    }
    frame.render_widget(Paragraph::new(lines), inner);
    false
}

/// Returns whether a visible working-session animation needs another frame.
pub fn draw(frame: &mut Frame, view: &View, state: &DashboardState) -> bool {
    let mut viewport = session_columns::Viewport::default();
    draw_cached(frame, view, state, &mut viewport)
}

pub(super) fn draw_cached(
    frame: &mut Frame,
    view: &View,
    state: &DashboardState,
    viewport: &mut session_columns::Viewport,
) -> bool {
    let root = Layout::vertical([
        Constraint::Length(4),
        Constraint::Min(8),
        Constraint::Length(1),
    ])
    .split(frame.area());

    render_header(frame, root[0], state);

    let mut animated = false;
    if view.zoom {
        match view.focus {
            Panel::Workers => animated = render_workers(frame, root[1], view, state, viewport),
            Panel::Runtime => render_runtime(frame, root[1], view, state),
        }
    } else {
        // The AWS Host tab has at most 8 body lines, so give the spare rows to Sessions.
        let runtime = if view.tabs[Panel::Runtime as usize] == 0 {
            Constraint::Length(10.min(root[1].height * 2 / 5))
        } else {
            Constraint::Percentage(40)
        };
        let body = Layout::vertical([Constraint::Min(0), runtime]).split(root[1]);
        animated = render_workers(frame, body[0], view, state, viewport);
        render_runtime(frame, body[1], view, state);
    }

    render_footer(frame, root[2], view);
    animated
}

pub fn dump(view: &View, state: &DashboardState, width: u16, height: u16) -> Result<String> {
    dump_frame(width, height, |f| {
        draw(f, view, state);
    })
}

pub(super) fn dump_frame(width: u16, height: u16, draw: impl FnOnce(&mut Frame)) -> Result<String> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend)?;
    terminal.draw(draw)?;
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    Ok(out)
}
