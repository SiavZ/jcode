//! Purpose: Render worker and runtime tabs for interactive and plain text output.
//! Invariants: Zoom selects one panel. Text dumps render through the same frame and tab selection as the terminal.
//! Outbound module/file tree:
//! crates/jcode-serverless-tui/src/panels.rs
//! ├── crates/jcode-serverless-tui/src/cost.rs
//! ├── crates/jcode-serverless-tui/src/history.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/panel.rs
//! ├── crates/jcode-serverless-tui/src/session_columns.rs
//! ├── crates/jcode-serverless-tui/src/widgets.rs
//! ├── external: anyhow [runtime]
//! ├── external: ratatui [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless-tui/src/panels.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! └── crates/jcode-serverless-tui/src/runtime.rs
use super::*;

fn render_workers(frame: &mut Frame, area: Rect, view: &View, state: &DashboardState) {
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
        return;
    };

    if tab == 6 {
        history::render(frame, inner, snap, cursor, focused);
        return;
    }
    if matches!(tab, 0 | 4 | 5) {
        use session_columns::SessionPage;
        let page = match tab {
            4 => SessionPage::Accounts,
            5 => SessionPage::Environments,
            _ => SessionPage::Activity,
        };
        lines = session_columns::render_session_rows(
            snap,
            w,
            inner.height.saturating_sub(1) as usize,
            cursor,
            focused,
            now_unix_s(),
            page,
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
            for (idx, client) in snap.connected_clients.iter().enumerate() {
                let mut row: Spans = Vec::new();
                row.extend(pill("live ", Tone::Ok));
                let tenant_label = tenant_email(snap, &client.tenant_id);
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
            for (idx, worker) in snap.active_workers.iter().enumerate() {
                let mut row: Spans = Vec::new();
                row.extend(pill("live ", Tone::Ok));
                let tenant_label = tenant_email(snap, &worker.tenant_id);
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
}

fn render_runtime(frame: &mut Frame, area: Rect, view: &View, state: &DashboardState) {
    let block = panel_block(Panel::Runtime, view);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let w = inner.width as usize;
    let tab = view.tabs[Panel::Runtime as usize];

    let mut lines: Vec<Line<'static>> = Vec::new();
    if tab == 0 {
        if let Some(host) = &state.aws_host {
            let (label, tone) = match host.state.as_str() {
                "running" => ("Running", Tone::Ok),
                "pending" | "stopping" => (host.state.as_str(), Tone::Warn),
                "stopped" => ("Stopped", Tone::Plain),
                "not_provisioned" => ("Not provisioned", Tone::Plain),
                _ => ("Error", Tone::Bad),
            };
            let mut row = vec![s("AWS EC2 Host: ", MUTED)];
            row.extend(pill(label, tone));
            row.push(s(format!("  (region {})", host.region), MUTED));
            if let Some(summary) = cost::summary(host) {
                row.push(s(summary, MUTED));
            }
            lines.push(fit_line(row, w));
            if let Some(id) = &host.instance_id {
                lines.push(fit_line(
                    vec![
                        s("Instance:     ", MUTED),
                        bold(id.clone(), INK),
                        s(
                            format!(
                                "  {}  ·  {}",
                                host.instance_type.as_deref().unwrap_or("-"),
                                host.az.as_deref().unwrap_or("-")
                            ),
                            MUTED,
                        ),
                    ],
                    w,
                ));
                lines.push(fit_line(
                    vec![
                        s("Public IP:    ", MUTED),
                        bold(
                            host.public_ip.clone().unwrap_or_else(|| "-".to_string()),
                            ACCENT,
                        ),
                        s(
                            format!("  name: {}", host.name.as_deref().unwrap_or("-")),
                            MUTED,
                        ),
                    ],
                    w,
                ));
            } else {
                lines.push(fit_line(vec![s(host.detail.clone(), MUTED)], w));
            }
        } else {
            lines.push(fit_line(vec![s("Checking AWS EC2 host status…", MUTED)], w));
        }

        if let Some(snap) = &state.snapshot
            && let Some(res) = &snap.host
        {
            let cpu_left = 100u8.saturating_sub(res.cpu_pct);
            let mem_used_pct = (res.mem_used_mb * 100)
                .checked_div(res.mem_total_mb)
                .map_or(0, |pct| pct.min(100) as u8);
            let mem_left = 100u8.saturating_sub(mem_used_pct);
            let disk_used_pct = if res.disk_total_gb <= 0.01 {
                0
            } else {
                ((res.disk_used_gb / res.disk_total_gb) * 100.0).clamp(0.0, 100.0) as u8
            };
            let disk_left = 100u8.saturating_sub(disk_used_pct);

            let mut cpu_row = vec![s("CPU:          ", MUTED)];
            cpu_row.extend(limit_bar(cpu_left, 12));
            cpu_row.push(s(
                format!("  ({}% used · load {:.2})", res.cpu_pct, res.load_1m),
                MUTED,
            ));
            lines.push(fit_line(cpu_row, w));

            let mut ram_row = vec![s("RAM:          ", MUTED)];
            ram_row.extend(limit_bar(mem_left, 12));
            ram_row.push(s(
                format!(
                    "  ({} / {} MB · {}% used)",
                    res.mem_used_mb, res.mem_total_mb, mem_used_pct
                ),
                MUTED,
            ));
            lines.push(fit_line(ram_row, w));

            let mut disk_row = vec![s("Disk:         ", MUTED)];
            disk_row.extend(limit_bar(disk_left, 12));
            disk_row.push(s(
                format!(
                    "  ({:.1} / {:.1} GB · {}% used)",
                    res.disk_used_gb, res.disk_total_gb, disk_used_pct
                ),
                MUTED,
            ));
            lines.push(fit_line(disk_row, w));

            if let Some(prof) = &res.memory_profile {
                lines.push(fit_line(
                    vec![
                        s("RAM Profile:  ", MUTED),
                        s("gateway ", FAINT),
                        bold(format!("{}MB", prof.gateway_rss_mb), ACCENT),
                        s(" · auth-proxy ", FAINT),
                        bold(format!("{}MB", prof.auth_proxy_rss_mb), GOOD),
                        s(" · caddy ", FAINT),
                        bold(format!("{}MB", prof.caddy_rss_mb), INK),
                        s(" · sessions ", FAINT),
                        bold(format!("{}KB", prof.session_data_kb), INK),
                        s(" · OS/other ", FAINT),
                        s(format!("{}MB", prof.other_rss_mb), MUTED),
                    ],
                    w,
                ));
            }
            let mut row = vec![s("Disk Profile: ", MUTED)];
            if let Some(profile) = &res.disk_profile {
                for (label, size) in [
                    ("storage ", profile.storage_kib),
                    (" · logs ", profile.logs_kib),
                    (" · runtime ", profile.runtime_kib),
                ] {
                    row.push(s(label, FAINT));
                    row.push(bold(
                        match size {
                            Some(kib) if kib < 1024 => format!("{kib}KiB"),
                            Some(kib) => format!("{:.1}MiB", kib as f64 / 1024.0),
                            None => "n/a".into(),
                        },
                        INK,
                    ));
                }
            } else {
                row.push(s("Unavailable", MUTED));
            }
            lines.push(fit_line(row, w));
        }
    } else if tab == 1 {
        if let Some(snap) = &state.snapshot {
            let total_keys: usize = snap.vault.iter().map(|v| v.providers.len()).sum();
            let mut hdr = vec![s("BYOK Vault: ", MUTED)];
            if snap.vault.is_empty() {
                hdr.extend(pill("Empty", Tone::Plain));
            } else {
                hdr.extend(pill("Active", Tone::Ok));
            }
            hdr.push(s(
                format!(
                    "  ·  {} tenant(s)  ·  {} provider key(s)",
                    snap.vault.len(),
                    total_keys
                ),
                MUTED,
            ));
            lines.push(fit_line(hdr, w));
            if snap.vault.is_empty() {
                lines.push(fit_line(
                    vec![s("No BYOK credentials imported into AuthProxy yet.", MUTED)],
                    w,
                ));
            } else {
                lines.push(fit_line(
                    vec![bold(
                        "TENANT EMAIL                         AGE     STORED PROVIDERS",
                        HEADER,
                    )],
                    w,
                ));
                for entry in snap.vault.iter().take(8) {
                    let label = tenant_email(snap, &entry.tenant_id);
                    let age = tenant_age(snap, &entry.tenant_id);
                    let age_fg = session_columns::age_color(&age);
                    let mut spans = vec![s(format!("{:<36} ", clip_str(label, 36)), age_fg)];
                    spans.push(s(format!("{:<7} ", age), age_fg));
                    for (i, provider) in entry.providers.iter().enumerate() {
                        if i > 0 {
                            spans.push(s(", ", MUTED));
                        }
                        spans.push(bold(provider, provider_color(provider)));
                    }
                    lines.push(fit_line(spans, w));
                }
            }
        } else {
            lines.push(fit_line(vec![s("Disconnected from gateway.", MUTED)], w));
        }
    } else if tab == 2 {
        if let Some(snap) = &state.snapshot {
            lines.push(fit_line(
                vec![
                    s("Auth Proxy:   ", MUTED),
                    bold(snap.proxy_endpoint.clone(), INK),
                ],
                w,
            ));
            lines.push(fit_line(
                vec![
                    s("Tenant Store: ", MUTED),
                    s(snap.storage_root.clone(), INK),
                ],
                w,
            ));
            lines.push(fit_line(
                vec![
                    s("Secret Model: ", MUTED),
                    s("zero secrets in gateway (out-of-process AuthProxy)", GOOD),
                ],
                w,
            ));
        } else {
            lines.push(fit_line(vec![s("Disconnected from gateway.", MUTED)], w));
        }
    } else if tab == 5 {
        if let Some(snap) = &state.snapshot {
            lines.extend(onboarding_lines(snap, now_unix_s(), w));
        } else {
            lines.push(fit_line(vec![s("Disconnected from gateway.", MUTED)], w));
        }
    } else if tab == 4 {
        lines.extend(state.billing.lines(w));
        lines.extend(cost::lines(state.aws_host.as_ref(), w));
    } else {
        lines.push(fit_line(
            vec![s("GET  /health", GOOD), s("  liveness probe", MUTED)],
            w,
        ));
        lines.push(fit_line(
            vec![
                s("GET  /v1/admin/status", GOOD),
                s("  live runtime telemetry", MUTED),
            ],
            w,
        ));
        lines.push(fit_line(
            vec![
                s("POST /v1/sessions/:id/worker", ACCENT),
                s("  reverse exec-worker upgrade", MUTED),
            ],
            w,
        ));
        lines.push(fit_line(
            vec![
                s("POST /v1/sessions/:id/turn", ACCENT),
                s("  live agent loop turn", MUTED),
            ],
            w,
        ));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn draw(frame: &mut Frame, view: &View, state: &DashboardState) {
    let root = Layout::vertical([
        Constraint::Length(4),
        Constraint::Min(8),
        Constraint::Length(1),
    ])
    .split(frame.area());

    render_header(frame, root[0], state);

    if view.zoom {
        match view.focus {
            Panel::Workers => render_workers(frame, root[1], view, state),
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
        render_workers(frame, body[0], view, state);
        render_runtime(frame, body[1], view, state);
    }

    render_footer(frame, root[2], view);
}

pub fn dump(view: &View, state: &DashboardState, width: u16, height: u16) -> Result<String> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend)?;
    terminal.draw(|f| draw(f, view, state))?;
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
