// Purpose: Verify colored prompt ordinals, legacy previews and onboarding timeline markers.
// Invariants: Keep the prompt text color independent of its ordinal and mark only gateway-confirmed sessions.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/dashboard_part_01_tests.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/onboarding.rs
// ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
// └── crates/jcode-serverless-tui/src/widgets.rs
#[test]
fn prompt_ordinal_has_its_own_color_and_legacy_previews_remain_unmodified() {
    let mut snap = demo_snapshot();
    for (n, fg) in [
        (1, BAD),
        (9, BAD),
        (10, WARN),
        (49, WARN),
        (50, GOOD),
        (999, GOOD),
    ] {
        snap.session_usage[0].prompt_count = Some(n);
        let rows = session_lines(&snap, 260, 30, 0, true, now_unix_s());
        let line = rows
            .iter()
            .find(|line| line.to_string().contains("Run the tests"))
            .unwrap();
        assert!(
            line.spans
                .iter()
                .any(|s| s.content == format!("{n}>") && s.style.fg == Some(fg))
        );
        assert!(
            line.spans
                .iter()
                .any(|s| s.content == "Run the tests" && s.style.fg == Some(INK))
        );
    }
    snap.session_usage[0].prompt_count = None;
    let rows = session_lines(&snap, 260, 30, 0, true, now_unix_s());
    assert!(
        rows.iter()
            .any(|line| line.to_string().contains("Run the tests")
                && !line.to_string().contains('>'))
    );
}

#[test]
fn onboarding_rows_are_marked_and_timeline_is_shown() {
    let snap = demo_snapshot();
    let rows: Vec<String> = session_lines(&snap, 140, 20, 0, false, now_unix_s())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        rows.iter()
            .any(|r| r.contains("Closed") && r.contains("◆ jeremy@")),
        "{rows:#?}"
    );
    assert!(rows.iter().filter(|r| r.contains('◆')).count() == 1);
    let text: Vec<String> =
        crate::onboarding_lines(&Snapshot::prepare(snap.clone()), now_unix_s(), 120, 20)
            .iter()
            .map(ToString::to_string)
            .collect();
    let text = text.join("\n");
    assert!(text.contains("STUCK") && text.contains("1 stuck"), "{text}");
    assert!(text.contains("grant") && text.contains("not in the uploaded vault"));
    let mut empty = snap;
    empty.onboarding.clear();
    let text =
        crate::onboarding_lines(&Snapshot::prepare(empty), now_unix_s(), 120, 20)[0].to_string();
    assert!(text.contains("no onboarding data"));
}

#[test]
fn accounts_show_only_matching_tenant_feedback() {
    let mut snap = demo_snapshot();
    snap.onboarding[0].feedback = Some(jcode_serverless::gateway::ExperienceFeedback {
        rating: Some(4),
        comment: "Fast setup".into(),
    });
    let rows = session_columns::account_lines(&snap, 160, 30, 0, false, now_unix_s());
    assert!(rows[0].to_string().contains("FEEDBACK"));
    assert!(
        rows.iter()
            .any(|r| r.to_string().contains("4/5 Fast setup"))
    );
    snap.onboarding[0].tenant_id = "unrelated".into();
    assert!(
        session_columns::account_lines(&snap, 160, 30, 0, true, now_unix_s())
            .iter()
            .all(|r| !r.to_string().contains("Fast setup"))
    );
}
