// Purpose: Exercise tenant labels, status colors, keyboard focus and layout at multiple widths.
// Invariants: Never display opaque tenant IDs in place of email.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/dashboard_tests.rs
// ├── crates/jcode-serverless-tui/src/dashboard_part_01_tests.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests/accounting.rs
// ├── crates/jcode-serverless-tui/src/dashboard_tests/refresh.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/panel.rs
// ├── crates/jcode-serverless-tui/src/panels.rs
// ├── crates/jcode-serverless-tui/src/session_columns.rs
// ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: crossterm [test]
// └── external: serde_json [test]
use super::*;
use crate::session_columns::closed_status_color;

#[path = "dashboard_tests/accounting.rs"]
mod accounting;
#[path = "dashboard_tests/refresh.rs"]
mod refresh;

#[test]
fn tenant_labels_use_email_and_never_fall_back_to_ids() {
    let mut snapshot = demo_snapshot();
    assert_eq!(
        Snapshot::prepare(snapshot.clone()).email("jeremy"),
        "jeremy@example.com"
    );
    assert_eq!(
        Snapshot::prepare(snapshot.clone()).email("opaque-tenant-id"),
        "Email unavailable"
    );
    snapshot.vault[0].email = Some("  ".into());
    assert_eq!(
        Snapshot::prepare(snapshot.clone()).email("jeremy"),
        "Email unavailable"
    );
    snapshot
        .tenant_entitlements
        .retain(|e| e.tenant_id != "jeremy");
    snapshot
        .tenant_entitlements
        .push(jcode_serverless::gateway::TenantEntitlementSnapshot {
            email: Some("new@user.dev".into()),
            tenant_id: "jeremy".into(),
            account_created_at_unix_s: None,
            remaining_seconds: None,
            limit_seconds: None,
            plan: None,
        });
    assert_eq!(
        Snapshot::prepare(snapshot.clone()).email("jeremy"),
        "new@user.dev"
    );
}

#[test]
fn all_tenant_tables_render_email_instead_of_opaque_ids() {
    let mut snapshot = demo_snapshot();
    for client in &mut snapshot.connected_clients {
        client.tenant_id = "opaque-private-id".into();
    }
    for worker in &mut snapshot.active_workers {
        worker.tenant_id = "opaque-private-id".into();
    }
    for turn in &mut snapshot.recent_turns {
        turn.tenant_id = "opaque-private-id".into();
    }
    snapshot.vault = vec![VaultTenantSummary {
        tenant_id: "opaque-private-id".into(),
        email: Some("operator@example.com".into()),
        providers: vec!["anthropic".into()],
    }];
    let mut state = DashboardState {
        snapshot: Some(Snapshot::prepare(snapshot.clone())),
        gateway_url: "demo".into(),
        demo: true,
        poll_count: 1,
        ..Default::default()
    };
    for (panel, tab) in [
        (Panel::Workers, 0),
        (Panel::Workers, 1),
        (Panel::Workers, 2),
        (Panel::Runtime, 1),
    ] {
        let mut view = View {
            focus: panel,
            zoom: true,
            ..View::default()
        };
        view.tabs[panel as usize] = tab;
        let output = dump(&view, &state, 120, 34).unwrap();
        assert!(output.contains("operator@example.com"), "{output}");
        assert!(!output.contains("opaque-private-id"));
    }
    snapshot.vault[0].email = None;
    state.snapshot = Some(Snapshot::prepare(snapshot));
    let output = dump(&View::default(), &state, 120, 34).unwrap();
    assert!(output.contains("Email unavailable"));
    assert!(!output.contains("opaque-private-id"));
}

#[test]
fn sessions_show_exact_age_or_unknown_and_scroll_past_live_rows() {
    let mut snap = demo_snapshot();
    snap.closed_sessions[0].closed_at_unix_s = Some(100);
    snap.recent_turns[0].session_id = "legacy_session".into();
    let rows: Vec<_> = session_lines(&snap, 170, 40, 0, true, 225)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        rows.iter().filter(|line| line.contains("Working")).count(),
        1
    );
    assert!(rows.iter().any(|line| line.contains("Idle")));
    assert!(rows.iter().all(|line| !line.contains("sess_")));
    assert!(
        rows.iter().any(|line| line.contains("Closed 2m 5s ago")),
        "{rows:#?}"
    );
    let scrolled = session_lines(&snap, 55, 1, usize::MAX, true, 225);
    assert_eq!(scrolled.len(), 2);
    let last = scrolled[1].to_string();
    assert!(last.contains("Offline") && last.contains("(?)"), "{last}");
}

#[test]
fn session_status_colors_distinguish_live_closed_and_unconfirmed_offline() {
    let mut snap = demo_snapshot();
    snap.recent_turns[0].session_id = "legacy_session".into();
    let check = |snap: &GatewayStatusSnapshot, label: &str, color| {
        for width in [60, 170] {
            let rows = session_lines(snap, width, 40, 0, true, now_unix_s());
            assert!(
                rows.iter()
                    .skip(1)
                    .filter_map(|row| row.spans.first())
                    .any(|s| s.content.contains(label) && s.style.fg == Some(color)),
                "{label} at {width}"
            );
        }
    };
    for (label, color) in [
        ("Working", GOOD),
        ("Idle", WARN),
        ("Closed", MUTED),
        ("Offline", BAD),
    ] {
        check(&snap, label, color);
    }
    snap.working_sessions = None;
    snap.active_turns = 1;
    check(&snap, "Connected", INPUT_TINT);
}

#[test]
fn closed_sessions_turn_red_when_never_answered_or_failed() {
    use jcode_serverless::gateway::SessionUsageSnapshot;
    let row = |prompt: bool, tokens: Option<u64>| SessionUsageSnapshot {
        last_prompt: prompt.then(|| "hi".into()),
        tokens,
        ..serde_json::from_value(serde_json::json!({
            "tenant_id": "t", "session_id": "s", "provider": null,
            "model": null, "tokens": null, "api_cost_usd": null
        }))
        .unwrap()
    };
    assert_eq!(closed_status_color(None), MUTED);
    assert_eq!(closed_status_color(Some(&row(false, None))), MUTED);
    assert_eq!(closed_status_color(Some(&row(true, Some(10)))), MUTED);
    assert_eq!(closed_status_color(Some(&row(true, None))), BAD);
}

#[test]
fn last_error_shows_age_and_selected_detail_even_on_narrow_terminals() {
    let mut snap = demo_snapshot();
    snap.session_usage[0].last_error.as_mut().unwrap().at_unix_s = 100;
    let key = (
        &*snap.session_usage[0].tenant_id,
        &*snap.session_usage[0].session_id,
    );
    let cursor = live_sessions(&snap).iter().position(|k| *k == key).unwrap();
    for (width, now, age) in [(135, 225, "2m"), (60, 3700, "1h"), (120, 90, "0s")] {
        let rows = session_lines(&snap, width, 4, cursor, true, now);
        assert!(rows.len() <= 5);
        if width >= 110 {
            assert!(rows[0].to_string().contains("LAST ERROR"));
            assert!(
                rows.iter()
                    .any(|r| r.to_string().contains(&format!("{age} ago 409")))
            );
        }
        assert!(rows.last().unwrap().to_string().starts_with(&format!(
            "Last error ({age} ago): 409: selected serverless account"
        )));
    }
    snap.session_usage[0].last_error = None;
    let rows = session_lines(&snap, 135, 4, cursor, true, 225);
    assert!(
        rows.iter()
            .skip(1)
            .all(|r| r.to_string().trim_end().ends_with('-'))
    );
}

#[test]
fn keyboard_focus_cycles_between_sessions_and_runtime() {
    let mut view = View::default();
    let mut refresh = false;
    for (key, panel, tab) in [
        (KeyCode::Left, Panel::Workers, "History"),
        (KeyCode::Tab, Panel::Runtime, "AWS Host"),
        (KeyCode::Right, Panel::Runtime, "Vault"),
        (KeyCode::Tab, Panel::Workers, "History"),
        (KeyCode::BackTab, Panel::Runtime, "Vault"),
    ] {
        assert!(view.on_key(key, KeyModifiers::NONE, &mut refresh));
        assert_eq!(view.focus, panel);
        assert_eq!(panel.tabs()[view.tabs[panel as usize]], tab);
    }
}

#[test]
fn dump_renders_cleanly_at_standard_and_narrow_widths() {
    let state = DashboardState {
        gateway_url: "http://ec2-serverless.internal:8788".to_string(),
        demo: true,
        snapshot: Some(Snapshot::prepare(demo_snapshot())),
        aws_host: Some(AwsHostStatus {
            region: "us-east-1".to_string(),
            state: "not_provisioned".to_string(),
            instance_id: None,
            name: None,
            instance_type: None,
            public_ip: None,
            az: None,
            detail: "No EC2 instance named *serverless* yet".to_string(),
        }),
        last_fetch_unix_s: now_unix_s(),
        poll_count: 1,
        ..Default::default()
    };
    let view = View::default();

    let wide = dump(&view, &state, 135, 34).unwrap();
    assert!(wide.contains("Jcode Serverless Runtime"));
    assert!(wide.contains("Workers"));
    assert!(wide.contains("Sessions · Clients · Workers · Tenants"));
    assert!(!wide.contains("Turns · Latency"));
    let sessions_border = wide
        .lines()
        .find(|line| line.contains("Sessions ·"))
        .unwrap();
    assert_eq!(sessions_border.chars().position(|c| c == '╮'), Some(134));
    assert!(wide.contains("AWS Host"));
    let expanded = dump(&view, &state, 320, 34).unwrap();
    let worker = expanded.lines().find(|line| line.contains("12K↑")).unwrap();
    assert!(worker.contains("serverless"), "{worker}");
    let wider = dump(&view, &state, 170, 34).unwrap();
    assert!(wider.contains("DIR / REPO"));
    assert!(
        wider.contains("CPU% RAM DISK") && wider.contains("7.2% 42.0M 1.5M"),
        "{wider}"
    );
    for value in [
        "TOKENS",
        "API EST $",
        "MODEL",
        "PROVIDER",
        "12K↑ 840↓",
        "$0.083",
        "sonnet",
        "LAST PRO",
        "RUNTIME/CLIENT",
        "1.2.1/1.5.0-dev",
        "PLAN TITLE",
        "Linux",
        "Test suite",
        "1.5.0-dev",
        "Runtime v1.2.2",
        "3> Run t",
    ] {
        assert!(wide.contains(value), "{value}: {wide}");
    }
    assert!(wide.contains("Disk Profile: storage 384KiB · logs 32.0MiB · runtime 96.0MiB"));
    assert!(wide.contains("jeremy@example.com"));
    assert!(wide.contains("AGE") && wide.contains("84d"));
    assert_eq!(wide.lines().count(), 34);

    // Narrow terminal: must still render exact line count with zero wrapping panics.
    let narrow = dump(&view, &state, 60, 24).unwrap();
    assert_eq!(narrow.lines().count(), 24);
    for value in [
        "TOKENS",
        "API EST $",
        "12K↑ 840↓",
        "$0.083",
        "LAST PRO",
        "3> Run",
    ] {
        assert!(narrow.contains(value), "{narrow}");
    }

    let mut state = state;
    let mut legacy = serde_json::to_value(demo_snapshot()).unwrap();
    legacy["session_usage"][0]
        .as_object_mut()
        .unwrap()
        .remove("last_prompt");
    let old: GatewayStatusSnapshot = serde_json::from_value(legacy.clone()).unwrap();
    assert!(old.session_usage[0].last_prompt.is_none());
    legacy.as_object_mut().unwrap().remove("session_usage");
    legacy["host"]
        .as_object_mut()
        .unwrap()
        .remove("disk_profile");
    let snap: GatewayStatusSnapshot = serde_json::from_value(legacy).unwrap();
    assert!(snap.session_usage.is_empty());
    state.snapshot = Some(Snapshot::prepare(snap));
    assert!(
        dump(&view, &state, 120, 34)
            .unwrap()
            .contains("Disk Profile: Unavailable")
    );
}

include!("dashboard_part_01_tests.rs");
