// Purpose: Exercise managed and peer session cards with waits, messages, progress, empty inputs and overflow.
// Invariants: Check selection and attention markers without duplicating the pinned swarm list in automatic placement.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

/// The legacy renderer remains usable, but managed agents no longer make
/// the redundant swarm margin widget eligible for layout.
#[test]
fn swarm_widget_dock_mode_lists_managed_agents() {
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            managed_members: vec![
                managed_member("researcher", "running", Some("coordinator")),
                managed_member("reviewer", "completed", None),
            ],
            selected: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(!data.has_data_for(WidgetKind::SwarmStatus));
    // Managing agents bumps the dock's effective priority near the top.
    assert!(data.effective_priority(WidgetKind::SwarmStatus) < WidgetKind::SwarmStatus.priority());

    let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, 34, 10));
    let title = lines_text_concat(framed.title.as_slice());
    assert!(title.contains("1/2 active"), "got: {title}");
    let footer = lines_text_concat(framed.footer_right.as_slice());
    assert!(footer.is_empty(), "plan meter must not render: {footer}");
    assert!(!lines_text_concat(&framed.lines).contains("2/5"));
    // One row per agent: working agents before finished ones.
    assert_eq!(framed.lines.len(), 2, "one row per agent");
    let rows: Vec<String> = framed
        .lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(rows[0].contains("★ researcher"), "{rows:?}");
    assert!(
        !rows[0].contains("2/5"),
        "todo progress must not appear on the row: {rows:?}"
    );
    assert!(rows[1].starts_with("✓ reviewer"), "{rows:?}");
    for line in &framed.lines {
        assert!(line.width() <= 34, "row too wide: {rows:?}");
    }
    let h = calculate_widget_height(WidgetKind::SwarmStatus, &data, 36, 20);
    assert_eq!(h, 0, "removed swarm widget must not reserve space");
}

#[test]
fn swarm_dock_surfaces_attention_and_collapses_overflow() {
    let mut failed = managed_member("reviewer", "failed", None);
    failed.detail = Some("cargo test failed".to_string());
    let mut members: Vec<_> = (0..8)
        .map(|i| managed_member(&format!("w{i}"), "completed", None))
        .collect();
    members.push(failed);
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            managed_members: members,
            ..Default::default()
        }),
        ..Default::default()
    };
    let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, 40, 20));
    let first: String = framed.lines[0]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(
        first.contains("reviewer") && first.contains("cargo test failed"),
        "{first}"
    );
    assert!(lines_text(framed.title_right.as_slice()).contains("⚠ 1"));
    assert_eq!(framed.lines.len(), 6, "rows capped");
    assert!(lines_text(framed.footer.as_slice()).contains("+3 more"));
    // Tiny sizes never panic or overflow.
    for (w, h) in [(0, 0), (1, 1), (8, 2), (14, 3)] {
        let f = super::super::render_swarm_widget(&data, Rect::new(0, 0, w, h));
        for line in &f.lines {
            assert!(line.width() <= usize::from(w), "w={w}");
        }
    }
}

#[test]
fn swarm_dock_shows_health_without_repeating_todo_activity() {
    let mut worker = managed_member("blowfish", "running", None);
    worker.detail = Some("You work across the toolchain and compiler runtime".to_string());
    worker.todo_items = vec![
        crate::protocol::SwarmTodoItem {
            content: "Measure baseline".to_string(),
            status: "completed".to_string(),
            tool_intents: Vec::new(),
        },
        crate::protocol::SwarmTodoItem {
            content: "Build the per-step ranking script for rustc passes".to_string(),
            status: "in_progress".to_string(),
            tool_intents: Vec::new(),
        },
    ];
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            managed_members: vec![worker],
            ..Default::default()
        }),
        ..Default::default()
    };
    let width = 40u16;
    let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, width, 10));
    let title = lines_text_concat(framed.title.as_slice());
    assert!(title.starts_with("🐝 1/1 active"), "icon only: {title}");
    assert!(!title.contains("Swarm"), "no spelled-out label: {title}");
    let row: String = framed.lines[0]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(
        row.contains(crate::id::session_icon("blowfish")),
        "agent icon: {row}"
    );
    assert!(
        !row.contains("blowfish"),
        "no spelled-out agent name: {row}"
    );
    assert!(row.contains("running"), "lifecycle health: {row}");
    assert!(
        !row.contains("You work across"),
        "no duplicate activity: {row}"
    );
    assert!(
        !row.contains("Build the per-step"),
        "todo must stay out: {row}"
    );
    assert!(
        !row.contains("...") && !row.contains('…'),
        "no ellipsis: {row}"
    );
    // The compact health row still respects the available display cells.
    assert!(
        unicode_width::UnicodeWidthStr::width(row.as_str()) <= usize::from(width),
        "{row}"
    );
}

#[test]
fn swarm_dock_preserves_messages_blockers_and_quiet_health() {
    for (status, detail, activity_age, expected) in [
        (
            "running",
            "DM from fox: tests ready",
            0,
            "DM from fox: tests ready",
        ),
        (
            "running",
            "Cross-swarm DM from fox: hello",
            0,
            "Cross-swarm DM from fox: hello",
        ),
        (
            "blocked",
            "Need approval to proceed",
            0,
            "Need approval to proceed",
        ),
        ("failed", "Tests failed", 0, "Tests failed"),
        ("running", "Implement parser", 180, "quiet 3m"),
        ("completed", "Implement parser", 180, "completed"),
    ] {
        let mut worker = managed_member("fox", status, None);
        worker.detail = Some(detail.to_string());
        worker.runtime.activity_age_secs = Some(activity_age);
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                managed_members: vec![worker],
                ..Default::default()
            }),
            ..Default::default()
        };
        let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, 80, 5));
        let row = lines_text_concat(&framed.lines);
        assert!(row.contains(expected), "{status}: {row}");
        assert!(!row.contains("streaming some work"), "{row}");
        for width in [0, 1, 8, 14, 24] {
            let narrow = super::super::render_swarm_widget(&data, Rect::new(0, 0, width, 5));
            assert!(
                narrow
                    .lines
                    .iter()
                    .all(|line| line.width() <= width as usize)
            );
        }
    }
}

/// Without managed members the legacy session-list rendering is preserved and
/// the widget stays out of layout (has_data_for is false).
#[test]
fn swarm_widget_without_managed_agents_stays_hidden_from_layout() {
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            session_count: 4,
            session_names: vec!["alpha".to_string()],
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(!data.has_data_for(WidgetKind::SwarmStatus));
    assert_eq!(
        calculate_widget_height(WidgetKind::SwarmStatus, &data, 34, 20),
        0
    );
}

#[test]
fn swarm_widget_renders_member_roles_and_details() {
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            session_count: 3,
            client_count: Some(1),
            members: vec![
                SwarmMemberStatus {
                    session_id: "coord-12345678".to_string(),
                    friendly_name: Some("coord".to_string()),
                    status: "running".to_string(),
                    detail: Some("orchestrating patch".to_string()),
                    task_label: None,
                    role: Some("coordinator".to_string()),
                    is_headless: None,
                    live_attachments: None,
                    status_age_secs: None,
                    output_tail: None,
                    report_back_to_session_id: None,
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
                SwarmMemberStatus {
                    session_id: "tree-12345678".to_string(),
                    friendly_name: Some("trees".to_string()),
                    status: "ready".to_string(),
                    detail: Some("worktree synced".to_string()),
                    task_label: None,
                    role: Some("agent".to_string()),
                    is_headless: None,
                    live_attachments: None,
                    status_age_secs: None,
                    output_tail: None,
                    report_back_to_session_id: None,
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };

    let text =
        lines_text(&super::super::render_swarm_widget(&data, Rect::new(0, 0, 80, 4)).all_lines());

    assert!(text.contains("3s"), "got: {text}");
    assert!(text.contains("1 client"), "got: {text}");
    assert!(text.contains("★"), "got: {text}");
    assert!(
        text.contains("coord running - orchestrating patch"),
        "got: {text}"
    );
    assert!(
        text.contains("trees ready - worktree synced"),
        "got: {text}"
    );
}

#[test]
fn swarm_widget_handles_empty_swarm_and_zero_area_without_panic() {
    // No swarm info at all: renders nothing.
    let data = InfoWidgetData::default();
    assert!(super::super::render_swarm_widget(&data, Rect::new(0, 0, 40, 4)).is_empty());

    // Empty swarm (no members, no names, no subagent status): only the stats line.
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo::default()),
        ..Default::default()
    };
    let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, 40, 4)).settle();
    assert_eq!(framed.lines.len(), 1, "expected only the stats line");
    // session_count == 0 and client_count == None: stats line is just the bee icon.
    let text = lines_text(&framed.all_lines());
    assert!(
        !text.contains("0s"),
        "zero sessions must not render: {text}"
    );

    // Zero-size rect must not panic or underflow.
    let _ = super::super::render_swarm_widget(&data, Rect::new(0, 0, 0, 0));
    let mut member_data = data.clone();
    member_data.swarm_info.as_mut().unwrap().members = vec![SwarmMemberStatus {
        session_id: "abc".to_string(),
        friendly_name: None,
        status: "running".to_string(),
        detail: None,
        task_label: None,
        role: None,
        is_headless: None,
        live_attachments: None,
        status_age_secs: None,
        output_tail: None,
        report_back_to_session_id: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
    }];
    let _ = super::super::render_swarm_widget(&member_data, Rect::new(0, 0, 0, 0));
    let _ = super::super::render_swarm_widget(&member_data, Rect::new(0, 0, 3, 1));
}

#[test]
fn swarm_widget_caps_member_rows_for_large_swarms() {
    let members: Vec<SwarmMemberStatus> = (0..500)
        .map(|i| SwarmMemberStatus {
            session_id: format!("session-{i:04}"),
            friendly_name: Some(format!("worker-{i}")),
            status: "running".to_string(),
            detail: Some("very long detail text that should be truncated".repeat(4)),
            task_label: None,
            role: None,
            is_headless: None,
            live_attachments: None,
            status_age_secs: None,
            output_tail: None,
            report_back_to_session_id: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        })
        .collect();
    let data = InfoWidgetData {
        swarm_info: Some(SwarmInfo {
            session_count: 500,
            client_count: Some(3),
            members,
            session_names: (0..500).map(|i| format!("worker-{i}")).collect(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let framed = super::super::render_swarm_widget(&data, Rect::new(0, 0, 30, 10));
    // Stats on the border, at most 3 member rows regardless of swarm size.
    assert_eq!(framed.lines.len(), 3, "expected capped member rows");
    let text = lines_text(&framed.all_lines());
    assert!(text.contains("500s"), "got: {text}");
    assert!(text.contains("3 clients"), "got: {text}");
}
