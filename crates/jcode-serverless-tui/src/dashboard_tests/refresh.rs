// Purpose: Test spinner ticks, shared frame indexes, offscreen scrolling and large fleet timing.
// Invariants: A static table asks for no fast ticks and a new poll replaces the whole index.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/dashboard_tests/refresh.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/panels.rs
// ├── crates/jcode-serverless/src/gateway.rs
// └── external: std [test]
use super::*;

#[test]
fn only_a_visible_foreground_spinner_requests_fast_ticks() {
    let snap = Snapshot::prepare(demo_snapshot());
    let table = |page: session_columns::SessionPage, width, cursor| {
        session_columns::render_session_rows(&snap, width, 1, page.view(cursor, true, 100), None).1
    };
    use session_columns::SessionPage::*;
    assert!(table(Activity, 120, 0));
    assert!(!table(Activity, 120, usize::MAX));
    assert!(!table(Accounts, 65, 0));
    assert!(table(Accounts, 160, 0));
    let state = DashboardState {
        snapshot: Some(snap),
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(120, 34)).unwrap();
    for tab in [1, 2, 3, 6] {
        let view = View {
            tabs: [tab, 0],
            ..View::default()
        };
        terminal.draw(|f| assert!(!draw(f, &view, &state))).unwrap();
    }
}

#[test]
fn frames_share_indexes_but_new_polls_replace_the_whole_generation() {
    let mut raw = demo_snapshot();
    let mut state = DashboardState {
        snapshot: Some(Snapshot::prepare(raw.clone())),
        gateway_url: "demo".into(),
        demo: true,
        poll_count: 1,
        ..Default::default()
    };
    let displayed = state.clone();
    let before = displayed.snapshot.as_ref().unwrap();
    assert!(Arc::ptr_eq(before, state.snapshot.as_ref().unwrap()));
    assert_eq!(before.live_count, live_sessions(&raw).len());
    assert_eq!(before.baseline.as_deref(), Some("1.2.1"));
    raw.session_usage[0].stable_version_at_use = Some("1.10.0".into());
    raw.working_sessions = Some(vec![("another".into(), "new".into())]);
    raw.vault[0].email = None;
    state.snapshot = Some(Snapshot::prepare(raw));
    let after = state.snapshot.as_ref().unwrap();
    assert_eq!(before.email("jeremy"), "jeremy@example.com");
    assert_eq!(after.email("jeremy"), "Email unavailable");
    assert_eq!(after.baseline.as_deref(), Some("1.10.0"));
    assert_eq!(
        session_columns::selected_session(before, 0).unwrap().1,
        "sess_jcode_main"
    );
    assert_eq!(
        session_columns::selected_session(after, 0).unwrap().1,
        "new"
    );
}

#[test]
fn offscreen_clients_and_workers_scroll_and_timeline_stops_at_the_viewport() {
    let mut raw = demo_snapshot();
    for i in 0..100 {
        let id = format!("session_{i}");
        let mut worker = raw.active_workers[0].clone();
        worker.session_id = id.clone();
        raw.active_workers.push(worker);
        let mut client = raw.connected_clients[0].clone();
        client.session_id = id;
        raw.connected_clients.push(client);
    }
    let snap = Snapshot::prepare(raw);
    for height in 0..6 {
        assert!(onboarding_lines(&snap, now_unix_s(), 120, height).len() <= height);
    }
    let state = DashboardState {
        snapshot: Some(snap),
        gateway_url: "demo".into(),
        demo: true,
        poll_count: 1,
        ..Default::default()
    };
    for tab in [1, 2] {
        let view = View {
            tabs: [tab, 0],
            cursor: [usize::MAX, 0],
            zoom: true,
            ..View::default()
        };
        let out = dump(&view, &state, 120, 20).unwrap();
        assert!(
            out.contains("session_99") && !out.contains("sess_jcode_main"),
            "{out}"
        );
    }
}

#[test]
fn the_selected_vault_row_is_highlighted_while_its_panel_has_focus() {
    let mut raw = demo_snapshot();
    raw.vault.truncate(1);
    let mut second = raw.vault[0].clone();
    second.tenant_id = "second".into();
    second.email = Some("second@example.com".into());
    raw.vault.push(second);
    let state = DashboardState {
        snapshot: Some(Snapshot::prepare(raw)),
        ..Default::default()
    };
    for focus in [Panel::Runtime, Panel::Workers] {
        let view = View {
            focus,
            tabs: [0, 1],
            cursor: [0, 1],
            zoom: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal
            .draw(|f| {
                draw(f, &view, &state);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let highlighted = (0..40u16).any(|y| {
            let row: String = (0..120u16).map(|x| buffer[(x, y)].symbol()).collect();
            row.contains("second@example.com")
                && (0..120u16).any(|x| buffer[(x, y)].bg == SELECTION)
        });
        assert_eq!(highlighted, focus == Panel::Runtime);
    }
}

/// Include sessions with no version baseline, duplicate tenants and long event lists.
fn large_fleet() -> GatewayStatusSnapshot {
    let mut snap = demo_snapshot();
    for i in 0..500 {
        let tenant = format!("tenant-{i:04}");
        let mut person = snap.onboarding[0].clone();
        person.tenant_id = tenant.clone();
        person.events = person.events.iter().cycle().take(20).cloned().collect();
        snap.onboarding.push(person);
        let mut account = snap.tenant_entitlements[0].clone();
        account.tenant_id = tenant.clone();
        account.email = Some(format!("{tenant}@example.com"));
        snap.tenant_entitlements.push(account);
        let mut worker = snap.active_workers[0].clone();
        worker.tenant_id = tenant.clone();
        snap.active_workers.push(worker);
        let mut client = snap.connected_clients[0].clone();
        client.tenant_id = tenant.clone();
        snap.connected_clients.push(client);
        for n in 0..10 {
            let mut usage = snap.session_usage[0].clone();
            usage.tenant_id = tenant.clone();
            usage.session_id = format!("session-{n}");
            usage.last_prompt = Some("A long prompt preview ".repeat(12));
            usage.last_error = None;
            if n % 2 == 0 {
                usage.stable_version_at_use = None;
            }
            let mut closed = snap.closed_sessions[0].clone();
            closed.tenant_id = tenant.clone();
            closed.session_id = usage.session_id.clone();
            snap.closed_sessions.push(closed);
            snap.session_usage.push(usage);
        }
    }
    snap
}

fn report(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    eprintln!("{label}: p50 {:?} p95 {:?}", samples[9], samples[18]);
}

/// The old generation can be expensive to release even after publication.
/// Measure all three stages separately from network or terminal latency.
#[test]
#[ignore = "manual dashboard latency benchmark"]
fn large_dashboard_refresh() {
    let body = serde_json::to_vec(&large_fleet()).unwrap();
    eprintln!("status: {} bytes", body.len());
    let (mut decode, mut index, mut retire) = (vec![], vec![], vec![]);
    for n in 0..21 {
        let start = Instant::now();
        let raw = admin::decode_status(&body).unwrap();
        let decoded = Instant::now();
        let snap = Snapshot::prepare(raw);
        let indexed = Instant::now();
        drop(std::hint::black_box(snap));
        if n > 0 {
            retire.push(indexed.elapsed());
            index.push(indexed - decoded);
            decode.push(decoded - start);
        }
    }
    report("decode", decode);
    report("index", index);
    report("retire", retire);
}

/// Time the same snapshot handoff and draw as the interactive loop.
#[test]
#[ignore = "manual dashboard latency benchmark"]
fn large_dashboard_frames() {
    let state = DashboardState {
        snapshot: Some(Snapshot::prepare(large_fleet())),
        gateway_url: "demo".into(),
        demo: true,
        poll_count: 1,
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(220, 60)).unwrap();
    let mut viewport = session_columns::Viewport::default();
    enum Scenario {
        Cold,
        Scroll,
        Cursor,
        Spinner,
    }
    use Scenario::*;
    for (label, tabs, scenario) in [
        ("sessions cold", [0, 0], Cold),
        ("sessions", [0, 0], Scroll),
        ("sessions cursor", [0, 0], Cursor),
        ("sessions spinner", [0, 0], Spinner),
        ("accounts cold", [4, 0], Cold),
        ("accounts", [4, 0], Scroll),
        ("environments", [5, 0], Scroll),
        ("clients", [1, 0], Scroll),
        ("workers", [2, 0], Scroll),
        ("onboarding", [3, 5], Scroll),
    ] {
        let mut view = View {
            tabs,
            ..View::default()
        };
        let mut samples = Vec::new();
        for n in 0..21 {
            view.cursor[0] = match scenario {
                Cold => {
                    viewport = session_columns::Viewport::default();
                    400 + n
                }
                Scroll => 400 + n,
                Cursor => 1 + n,
                Spinner => 0,
            };
            let start = Instant::now();
            let frame = state.clone();
            terminal
                .draw(|f| {
                    draw_cached(f, &view, &frame, &mut viewport);
                })
                .unwrap();
            drop(frame);
            if n > 0 {
                samples.push(start.elapsed());
            }
        }
        report(label, samples);
    }
}
