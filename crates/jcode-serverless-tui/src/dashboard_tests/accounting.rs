// Purpose: Test account columns, environment labels, provider colors and hour colors.
// Invariants: Missing usage stays distinct from zero and is never borrowed from another tenant.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/dashboard_tests/accounting.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
// ├── crates/jcode-serverless-tui/src/widgets.rs
// └── crates/jcode-serverless/src/gateway.rs
use super::*;

#[test]
fn missing_accounting_is_not_zero_or_borrowed_from_another_tenant() {
    let mut snap = demo_snapshot();
    snap.session_usage[0].tenant_id = "another-tenant".into();
    let rows = session_lines(&snap, 140, 20, 0, false, now_unix_s());
    let row = rows
        .iter()
        .map(ToString::to_string)
        .find(|s| s.contains("Working"))
        .unwrap();
    assert!(row.contains("anthropic")); // Legacy fallback: last turn's provider only.
    assert!(!row.contains("Run the tests"));
    assert!(!row.contains("sonnet") && !row.contains("12K↑ 840↓") && !row.contains('$'));
    assert!(
        row.split_whitespace()
            .collect::<Vec<_>>()
            .windows(3)
            .any(|v| v == ["-", "-", "anthropic"])
    );
}

#[test]
fn account_columns_show_current_tenant_entitlement_not_provider_or_session_plan() {
    let mut snap = demo_snapshot();
    for w in [60, 100, 190] {
        let rows = session_columns::account_lines(&snap, w, 30, 0, false, now_unix_s());
        let line = rows
            .iter()
            .find(|l| l.to_string().contains("Demo plan"))
            .unwrap()
            .to_string();
        assert!(
            line.contains("42.5h/50h") && line.contains("Demo plan"),
            "{line}"
        );
    }
    let rows = session_lines(&snap, 190, 30, 0, false, now_unix_s());
    assert!(rows[0].to_string().contains("HOURS LEFT/TOTAL"));
    snap.tenant_entitlements[0].tenant_id = "unrelated".into();
    assert!(
        session_columns::account_lines(&snap, 100, 30, 0, false, now_unix_s())
            .iter()
            .all(|r| !r.to_string().contains("Demo plan"))
    );
    let mut view = View::default();
    for tab in [4, 0] {
        view.on_key(KeyCode::Char('u'), KeyModifiers::NONE, &mut false);
        assert_eq!(view.tabs[0], tab);
    }
}

#[test]
fn environment_page_distinguishes_client_os_from_selected_executor_at_narrow_width() {
    let snap = demo_snapshot();
    let (rows, _) = session_columns::render_session_rows(
        &Snapshot::prepare(snap),
        58,
        20,
        session_columns::SessionPage::Environments.view(0, true, now_unix_s()),
        None,
    );
    assert!(rows[0].to_string().contains("EXEC ENV"));
    assert!(rows.iter().any(|r| {
        let text = r.to_string();
        text.contains("Linux") && text.contains("[remote] demo-runner")
    }));
}

#[test]
fn execution_env_tags_follow_reported_locality_not_the_worker_name() {
    let mut snap = demo_snapshot();
    snap.session_usage[0].execution_env = Some("jcode-cloud".into());
    for (locality, label) in [
        (Some(true), "[local] jcode-cloud"),
        (Some(false), "[remote] jcode-cloud"),
        (None, "jcode-cloud"),
    ] {
        snap.session_usage[0].execution_env_local = locality;
        let (rows, _) = session_columns::render_session_rows(
            &Snapshot::prepare(snap.clone()),
            130,
            20,
            session_columns::SessionPage::Environments.view(0, true, now_unix_s()),
            None,
        );
        assert!(
            rows.iter()
                .flat_map(|r| &r.spans)
                .any(|s| s.content == label)
        );
    }
}

#[test]
fn provider_tones_follow_login_catalog_including_custom_aliases() {
    for (id, color) in [
        ("OpenAI", GOOD),
        ("anthropic", GOOD),
        ("antigravity", GOOD),
        ("google", GOOD),
        ("groq", WARN),
        ("openrouter", WARN),
        ("compat", BAD),
        ("my-endpoint", BAD),
        ("", MUTED),
    ] {
        assert_eq!(provider_color(id), color, "{id}");
    }
}

#[test]
fn hours_and_subscription_colors_use_entitlement_values_before_clipping() {
    let mut snap = demo_snapshot();
    for (left, plan, quota_color, tier_color) in [
        (0, "free", BAD, WARN),
        (20, "pro", BAD, GOOD),
        (21, "plus", WARN, GOOD),
        (50, "max", WARN, GOOD),
        (51, "unrecognized", GOOD, ACCENT),
    ] {
        let e = &mut snap.tenant_entitlements[0];
        e.remaining_seconds = Some(left * 3600);
        e.limit_seconds = Some(100 * 3600);
        e.plan = Some(plan.into());
        let rows = session_columns::account_lines(&snap, 100, 30, 0, true, now_unix_s());
        for (text, fg) in [
            (format!("{left}h/100h"), quota_color),
            (plan.into(), tier_color),
        ] {
            assert!(
                rows.iter()
                    .flat_map(|r| &r.spans)
                    .any(|s| s.content == text && s.style.fg == Some(fg)),
                "{text}"
            );
        }
    }
}
