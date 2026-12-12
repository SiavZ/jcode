// Purpose: Preserve the dashboard tests implementation in bounded source parts.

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
    let text: Vec<String> = crate::onboarding_lines(&snap, now_unix_s(), 120)
        .iter()
        .map(ToString::to_string)
        .collect();
    let text = text.join("\n");
    assert!(text.contains("STUCK") && text.contains("1 stuck"), "{text}");
    assert!(text.contains("grant") && text.contains("not in the uploaded vault"));
    let mut empty = snap;
    empty.onboarding.clear();
    let text = crate::onboarding_lines(&empty, now_unix_s(), 120)[0].to_string();
    assert!(text.contains("no onboarding data"));
}
