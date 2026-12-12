// Purpose: Keep main helpers in bounded source units.


fn tenant_email<'a>(snapshot: &'a GatewayStatusSnapshot, tenant_id: &str) -> &'a str {
    snapshot
        .vault
        .iter()
        .find(|entry| entry.tenant_id == tenant_id)
        .and_then(|entry| entry.email.as_deref())
        .map(str::trim)
        .filter(|email| !email.is_empty())
        // Tenants without vault credentials still have a login email on disk.
        .or_else(|| {
            snapshot
                .tenant_entitlements
                .iter()
                .find(|e| e.tenant_id == tenant_id)
                .and_then(|e| e.email.as_deref())
                .map(str::trim)
                .filter(|email| !email.is_empty())
        })
        .unwrap_or("Email unavailable")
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
