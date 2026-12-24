// Purpose: Check lane dots, names, titles, icons and widths.
// Invariants: No row is wider than the terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages_tests/lanes.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
use super::*;

#[test]
fn shortcut_badges_are_hidden_and_respect_lane_width() {
    let mut item = assigned(todo("1", "Read types", "in_progress", Some(1)), "fox");
    item.group = Some("Parser".into());
    let mut worker = agent("fox", "running", Some("Reading types"), Some(12));
    for digit in [1, 9, 0, 10] {
        worker.shortcut = Some(digit);
        let rows = render(&[item.clone()], std::slice::from_ref(&worker), 120);
        assert!(
            rows.join("\n").contains('🦊') && !rows.join("\n").contains("[alt+"),
            "{rows:?}"
        );
        for width in 1..60 {
            for row in render(&[item.clone()], std::slice::from_ref(&worker), width) {
                assert!(row.width() <= usize::from(width), "width {width}: {row:?}");
            }
        }
    }
}

#[test]
fn shortcut_payload_is_optional_and_round_trips() {
    let mut worker: TodoCardAgent = serde_json::from_value(serde_json::json!({
        "session_id": "session_fox_1700000000", "status": "running"
    }))
    .unwrap();
    assert_eq!(worker.shortcut, None);
    assert!(
        serde_json::to_value(&worker)
            .unwrap()
            .get("shortcut")
            .is_none()
    );
    worker.shortcut = Some(0);
    let restored: TodoCardAgent =
        serde_json::from_value(serde_json::to_value(&worker).unwrap()).unwrap();
    assert_eq!(restored.shortcut, Some(0));
}

#[test]
fn inactive_lanes_keep_ownership_without_live_activity() {
    for status in ["completed", "pending"] {
        let mut item = assigned(todo("1", "Read types", status, None), "fox");
        item.group = Some("Parser".into());
        let agents = vec![agent("fox", "running", Some("Working elsewhere"), Some(12))];
        let rows = render(&[item], &agents, 120);
        assert_eq!(rows.join("\n").matches('🦊').count(), 1, "{rows:?}");
        assert!(!rows.join("\n").contains("Working elsewhere"), "{rows:?}");
        assert!(!rows.join("\n").contains("12s"), "{rows:?}");
    }
    let mut done = assigned(todo("1", "Finished", "completed", None), "fox");
    done.group = Some("Parser".into());
    let agents = vec![agent("fox", "failed", Some("Failure elsewhere"), Some(12))];
    let rows = render(&[done], &agents, 120);
    assert!(!rows.join("\n").contains("Failure elsewhere"), "{rows:?}");
}

#[test]
fn lane_dots_use_worker_items_once_and_fall_back_without_items() {
    let mut first = assigned(todo("1", "Parser task", "in_progress", Some(1)), "fox");
    first.group = Some("Parser".into());
    let mut second = assigned(todo("2", "Another task", "pending", Some(1)), "fox");
    second.group = Some("Parser".into());
    let mut worker = agent("fox", "running", None, None);
    worker.todo_statuses = vec![
        "completed".into(),
        "in_progress".into(),
        "pending".into(),
        "pending".into(),
    ];
    let items = [&first, &second];
    let agents = [worker];
    let statuses = lane_item_statuses(&items, &agents);
    assert_eq!(
        statuses,
        vec![
            ("completed", true),
            ("in_progress", true),
            ("pending", true),
            ("pending", true)
        ]
    );
    let strip = lane_strip_spans(&statuses, 4);
    assert_eq!(strip[0].content, "●");
    assert_eq!(strip[1].content, LIVE_DOT_SENTINEL);
    assert_eq!(strip[2].content, "○");
    assert_eq!(strip[3].content, "○");
    let rows = render(&[first.clone(), second.clone()], &agents, 120);
    let row = rows
        .iter()
        .find(|row| row.contains("Parser") && row.contains('🦊'))
        .unwrap();
    assert!(row.contains("○○"), "{rows:?}");
    assert_eq!(
        lane_item_statuses(&items, &[]),
        vec![("in_progress", false), ("pending", false)]
    );
}

#[test]
fn worker_dots_prefer_complete_status_snapshot() {
    let mut member: crate::protocol::SwarmMemberStatus =
        serde_json::from_value(serde_json::json!({
            "session_id": "worker", "status": "running",
            "todo_items": [{"content": "visible detail", "status": "in_progress"},
                           {"content": "retired", "status": "cancelled"}],
            "runtime": {"todo_statuses": ["completed", "cancelled", "completed", "in_progress", "pending"]}
        }))
        .unwrap();
    let snapshot = TodoCardAgent::from_member(&member);
    assert_eq!(
        snapshot.todo_statuses,
        ["completed", "completed", "in_progress", "pending"]
    );
    member.runtime.todo_statuses.clear();
    assert_eq!(
        TodoCardAgent::from_member(&member).todo_statuses,
        ["in_progress"]
    );
    let old: TodoCardAgent = serde_json::from_value(serde_json::json!({
        "session_id": "old-worker", "status": "ready"
    }))
    .unwrap();
    assert!(old.todo_statuses.is_empty());
}

#[test]
fn worker_dot_strip_fits_narrow_width() {
    let statuses = vec![("pending", false); 100];
    for width in 1..40 {
        let strip = lane_strip_spans(&statuses, width);
        assert!(width_of(&strip) <= width + 2);
    }
}

#[test]
fn each_lane_row_leads_with_dots_then_name_then_titles() {
    let rows = render(&grid_todos(), &[], 100);
    eprintln!("{}", rows.join("\n"));
    assert_fits(&rows, 100);
    let trimmed: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
    assert_eq!(trimmed[0], "phase 1 ●●○●●●  phase 2 ○○○");
    assert_eq!(
        &trimmed[1..],
        &[
            "●●○  parser       Extract lexer, Update callers, Add lexer tests",
            "●●   ui           Rename rails, Draw lane headers",
            "●    docs         Update tool desc",
            "○○   integration  Wire lanes into plan, End-to-end swarm test",
            "○    release      Build and commit",
        ],
        "{rows:?}"
    );
}

#[test]
fn narrow_rows_fold_finished_titles_and_never_wrap() {
    for width in [60u16, 40, 24, 14] {
        let rows = render(&grid_todos(), &[], width);
        eprintln!("--- {width}\n{}", rows.join("\n"));
        assert_fits(&rows, width);
        assert_eq!(rows.len(), 6, "one row per lane at {width}");
    }
    let rows = render(&grid_todos(), &[], 50);
    let parser = rows.iter().find(|r| r.contains("parser")).unwrap();
    // Long rows cap each title rather than hiding later ones.
    assert!(
        parser.contains("parser       Extract…, Update…, Add lex…")
            || parser.matches(", ").count() == 2,
        "{rows:?}"
    );
    // The fork's header fits the exact pips 6 cells narrower than upstream (30/18).
    assert!(render(&grid_todos(), &[], 24)[0].contains("1 ●●○●●●  2 ○○○"));
    let narrow_header = &render(&grid_todos(), &[], 14)[0];
    assert!(
        narrow_header.contains("1 ") && narrow_header.contains("2 "),
        "{narrow_header}"
    );
    assert!(
        !narrow_header.contains('/'),
        "should compress dots instead of showing counts: {narrow_header}"
    );
    assert!(
        narrow_header.contains('●') && narrow_header.contains('○'),
        "{narrow_header}"
    );
}

#[test]
fn gateway_lane_icons_survive_missing_member_snapshots() {
    let mut todos = grid_todos();
    let a = "gateway-swarm:::11111111-1111-4111-8111-111111111111";
    let b = "gateway-swarm:::22222222-2222-4222-8222-222222222222";
    todos[0].assigned_to = Some(a.into());
    todos[1].assigned_to = Some(a.into());
    todos[3].assigned_to = Some(b.into());
    let workers = [b, a].map(|id| TodoCardAgent {
        session_id: id.into(),
        status: "completed".into(),
        ..Default::default()
    });
    for snapshot in [&workers[..], &workers[..1], &[]] {
        let rows = render(&todos, snapshot, 120);
        assert!(rows[1].contains("parser 🦊"), "{rows:?}");
        assert!(rows[2].contains("ui 🐼"), "{rows:?}");
        if snapshot.is_empty() {
            assert_eq!(rows.len(), render(&grid_todos(), &[], 120).len());
        }
        assert_fits(&render(&todos, snapshot, 30), 30);
    }
}

#[test]
fn lane_row_keeps_ownership_and_tasks_while_live_activity_moves_to_footer() {
    let mut todos = grid_todos();
    todos[1].assigned_to = Some("fox".into());
    todos[3].assigned_to = Some("sheep".into());
    todos[5].assigned_to = Some("session_crab_1700000000".into());
    let agents = vec![
        agent("sheep", "completed", None, Some(120)),
        agent("fox", "running", Some("justrust test"), Some(64)),
        agent("crab", "failed", Some("build failed"), Some(5)),
    ];
    for width in [120u16, 60, 30] {
        let rows = render(&todos, &agents, width);
        eprintln!("--- {width}\n{}", rows.join("\n"));
        assert_fits(&rows, width);
        assert!(
            !rows[0].contains("🦊") && !rows[0].contains("🐑"),
            "lane owners should not repeat in header: {rows:?}"
        );
    }
    let rows = render(&todos, &agents, 120);
    let parser = rows.iter().find(|r| r.contains("parser")).unwrap();
    assert!(
        parser.contains("parser 🦊")
            && parser.contains("Update callers")
            && !parser.contains("justrust test"),
        "{rows:?}"
    );
    assert!(rows.iter().any(|r| r.contains("docs 🦀✗")), "{rows:?}");
}

#[test]
fn unstaged_agent_rows_keep_inline_chip() {
    let todos = vec![
        assigned(
            todo("1", "pinned band rendering", "in_progress", None),
            "fox",
        ),
        todo("2", "integrate", "pending", None),
    ];
    let agents = vec![agent("fox", "running", Some("justrust test"), Some(64))];
    let rows = render(&todos, &agents, 95);
    assert!(
        rows.iter()
            .any(|r| r.contains("pinned band rendering") && r.contains('🦊'))
            && rows
                .iter()
                .all(|r| !r.contains("justrust test") && !r.contains("1m")),
        "{rows:?}"
    );
}

#[test]
fn unknown_agent_falls_back_to_name_emoji_and_never_overflows() {
    let long = "x".repeat(200);
    let todos = vec![
        assigned(
            todo("1", &long, "in_progress", None),
            "session_fox_1700000000_abc",
        ),
        assigned(todo("2", "short", "in_progress", None), "zzz-not-a-session"),
    ];
    for width in [95u16, 40, 20] {
        let rows = render(&todos, &[], width);
        assert_fits(&rows, width);
        assert!(
            rows[1].contains("🦊"),
            "fallback emoji at {width}: {rows:?}"
        );
    }
    let rows = render(&todos, &[], 95);
    assert!(
        rows[2].trim_end().ends_with('z') && !rows[2].contains('💫'),
        "{rows:?}"
    );
}

#[test]
fn lane_name_shared_by_every_lane_is_not_drawn() {
    let same = [
        laned("a", "completed", 1, "main"),
        laned("b", "pending", 2, "main"),
    ];
    let rows = render(&same, &[], 120);
    assert!(rows.iter().all(|row| !row.contains("main")), "{rows:?}");
    let distinct = [
        laned("a", "completed", 1, "parser"),
        laned("b", "pending", 2, "ship"),
    ];
    let rows = render(&distinct, &[], 120).join("\n");
    assert!(rows.contains("parser") && rows.contains("ship"), "{rows}");
}
