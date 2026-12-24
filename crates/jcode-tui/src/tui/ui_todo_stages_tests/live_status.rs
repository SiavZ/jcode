// Purpose: Check worker status lines, waits and stop reasons on pinned and inline cards.
// Invariants: Compare with the status line that the input area draws.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages_tests/live_status.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_status.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_stage_lines.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
use super::*;

#[test]
fn terminal_worker_reason_beats_stale_intent_with_or_without_telemetry() {
    for status in ["failed", "stopped", "completed"] {
        for telemetry in [false, true] {
            let mut member: crate::protocol::SwarmMemberStatus = serde_json::from_value(serde_json::json!({
                "session_id":"session_fox_1700000000", "friendly_name":"fox", "status":status,
                "detail":"Actual terminal reason",
                "todo_items":[{"content":"Stale task", "status":"in_progress", "tool_intents":[{"tool_name":"bash", "intent":"Stale running intent", "status":"running"}]}]
            })).unwrap();
            if telemetry {
                member.runtime.live_status = Some(crate::protocol::SwarmLiveStatus {
                    phase: "running_tool".into(),
                    stop_reason: Some("Older stop reason".into()),
                    ..Default::default()
                });
            }
            let worker = TodoCardAgent::from_member(&member);
            assert_eq!(worker.activity.as_deref(), Some("Actual terminal reason"));
            let item = assigned(todo("1", "Task", "in_progress", Some(1)), "fox");
            let mut lines = Vec::new();
            push_lane_status_lines(&mut lines, &[&item], &[worker], "", 160);
            let text = lines[0].to_string();
            assert!(text.contains("Actual terminal reason"), "{text}");
            assert!(!text.contains("Stale") && !text.contains(LIVE_DOT_SENTINEL));
        }
    }
}

#[test]
fn lane_live_status_omits_transport_and_preserves_stop_precedence() {
    let mut item = assigned(todo("1", "Verify result", "in_progress", Some(1)), "fox");
    let mut worker = agent("fox", "running", Some("Verify result"), Some(1));
    worker.live_status = Some(crate::protocol::SwarmLiveStatus {
        phase: "running_tool".into(),
        elapsed_ms: 12_300,
        input_tokens: Some(12_345),
        output_tokens: Some(456),
        connection_type: Some("https/sse".into()),
        tool_name: Some("bash".into()),
        tool_intent: Some("Run 界 tests".into()),
        ..Default::default()
    });
    let mut compact = worker.live_status.clone().unwrap();
    compact.connection_type = None;
    let expected = super::super::super::super::input_ui::live_processing_status_line(
        &compact,
        Some(1.0),
        LIVE_DOT_SENTINEL,
    );
    let mut rows = Vec::new();
    push_lane_status_lines(&mut rows, &[&item], std::slice::from_ref(&worker), "", 160);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].to_string().contains(&expected.to_string()));
    assert!(!rows[0].to_string().contains("https"));
    assert!(!rows[0].to_string().contains(&worker.icon()));
    assert!(
        rows[0]
            .spans
            .iter()
            .any(|span| span.content == LIVE_DOT_SENTINEL && span.style.fg == Some(ai_color()))
    );
    for width in 0..100 {
        let mut rows = Vec::new();
        push_lane_status_lines(
            &mut rows,
            &[&item],
            std::slice::from_ref(&worker),
            "",
            width,
        );
        assert!(rows.iter().all(|row| row.width() <= width));
    }
    worker.wait_reason = Some("Waiting for hosted build".into());
    let mut rows = Vec::new();
    push_lane_status_lines(&mut rows, &[&item], std::slice::from_ref(&worker), "", 160);
    assert!(rows[0].to_string().contains("Waiting for hosted build"));
    assert!(!rows[0].to_string().contains(LIVE_DOT_SENTINEL));
    item.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Owner only".into(),
    });
    rows.clear();
    push_lane_status_lines(&mut rows, &[&item], &[worker], "", 160);
    assert!(
        rows.is_empty(),
        "Complete blocker suppresses live telemetry"
    );
}

#[test]
fn pinned_worker_status_hides_duplicate_intent_but_keeps_connection_progress() {
    let item = assigned(todo("1", "Verify result", "in_progress", Some(1)), "fox");
    let mut worker = agent("fox", "running", Some("Verify result"), Some(1));
    worker.live_status = Some(crate::protocol::SwarmLiveStatus {
        phase: "running_tool".into(),
        tool_name: Some("bash".into()),
        tool_intent: Some("Verify result".into()),
        connection_type: Some("websocket".into()),
        status_detail: Some("opening websocket".into()),
        ..Default::default()
    });
    let mut rows = Vec::new();
    push_lane_status_lines(&mut rows, &[&item], std::slice::from_ref(&worker), "", 160);
    let text = rows[0].to_string();
    assert!(text.contains("bash"), "{text}");
    assert!(!text.contains("Verify result"), "{text}");
    assert!(!text.contains("websocket"), "{text}");

    let live = worker.live_status.as_mut().unwrap();
    live.phase = "connecting".into();
    live.connection_phase = Some("authenticating".into());
    rows.clear();
    push_lane_status_lines(&mut rows, &[&item], &[worker], "", 160);
    assert!(rows[0].to_string().contains("refreshing auth"));
}

#[test]
fn pinned_lane_keeps_task_title_and_defers_live_telemetry_to_footer() {
    let mut item = laned(
        "Measure and optimize stock tests",
        "in_progress",
        1,
        "Rewrite slow tests",
    );
    item.assigned_to = Some("fox".into());
    let mut worker = agent("fox", "running", None, Some(12));
    worker.live_status = Some(crate::protocol::SwarmLiveStatus {
        phase: "running_tool".into(),
        elapsed_ms: 481_000,
        tool_name: Some("bash".into()),
        tool_intent: Some("Run focused tests".into()),
        input_tokens: Some(61_000),
        output_tokens: Some(159),
        output_tps_milli: Some(26_900),
        connection_type: Some("websocket".into()),
        ..Default::default()
    });
    let rows = render(&[item.clone()], std::slice::from_ref(&worker), 180);
    assert_eq!(rows.len(), 2, "header plus one lane: {rows:?}");
    let lane = &rows[1];
    for label in ["Rewrite slow tests", "Measure and optimize stock tests"] {
        assert!(lane.contains(label), "missing task title {label}: {rows:?}");
    }
    for live in [
        "bash",
        "Run focused tests",
        "8m",
        "26.9 tps",
        "↑61k",
        "↓159",
    ] {
        assert!(
            !lane.contains(live),
            "live activity belongs in the agent footer: {rows:?}"
        );
    }
    assert_eq!(lane.matches('🦊').count(), 1, "{lane}");
    assert!(
        lane.trim_start().starts_with(LIVE_DOT_SENTINEL),
        "the task progress pip stays live: {lane}"
    );
    assert_eq!(
        lane.matches(LIVE_DOT_SENTINEL).count(),
        1,
        "one progress pip without another activity indicator: {lane}"
    );
    assert!(!lane.contains("websocket"));
    assert!(lane.contains("  "), "fixed columns use padding: {lane}");
    assert!(!lane.contains('│'));
    assert!(lane.contains("Measure and optimize stock tests"));
    for width in 1..160 {
        let rows = render(&[item.clone()], std::slice::from_ref(&worker), width);
        assert_eq!(rows.len(), 2, "one lane at width {width}: {rows:?}");
        assert_fits(&rows, width);
    }
}

#[test]
fn simultaneous_live_lanes_keep_columns_during_animation() {
    let mut items = Vec::new();
    let mut workers = Vec::new();
    for (owner, name, phase, count) in [
        ("fox", "Short", "thinking", 1),
        ("wolf", "界界界 long Unicode lane name", "running_tool", 30),
        ("sheep", "Waiting", "waiting", 2),
    ] {
        let mut item = laned("Task title remains in its column", "in_progress", 1, name);
        item.assigned_to = Some(owner.into());
        items.push(item);
        let mut worker = agent(owner, "running", None, Some(1));
        worker.todo_statuses = vec!["in_progress".into(); count];
        worker.wait_reason = (phase == "waiting").then(|| "Waiting for build".into());
        worker.live_status = Some(crate::protocol::SwarmLiveStatus {
            phase: phase.into(),
            tool_name: Some("bash".into()),
            tool_intent: Some("Long 界 intent ".repeat(40)),
            elapsed_ms: 9_999_000,
            input_tokens: Some(999_999),
            output_tokens: Some(999_999),
            ..Default::default()
        });
        workers.push(worker);
    }
    let refs: Vec<_> = items.iter().collect();
    for width in 0..260 {
        let mut lines = Vec::new();
        push_stage_lines(&mut lines, &refs, &workers, &[], "", width);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| line.width() <= width));
        if width >= 80 {
            let positions: Vec<_> = lines
                .iter()
                .map(|line| {
                    let text = line.to_string();
                    let status = text.find(" · ").expect("status column");
                    assert!(!text.contains('│'));
                    text[..status].width()
                })
                .collect();
            assert!(
                positions.iter().all(|p| *p == positions[0]),
                "{width}: {positions:?}"
            );
            let before: Vec<_> = lines.iter().map(|line| line.to_string()).collect();
            animate_lane_spinners(&mut lines);
            for (old, line) in before.iter().zip(&lines) {
                let new = line.to_string();
                assert!(!new.contains(LIVE_DOT_SENTINEL));
                assert_eq!(old.width(), new.width());
                let old_status = old.find(" · ").unwrap();
                let new_status = new.find(" · ").unwrap();
                assert_eq!(
                    &old[..old_status],
                    &new[..new_status],
                    "progress pips must not animate"
                );
                assert!(!new.contains('│'));
            }
        }
    }
}

#[test]
fn pinned_worker_states_keep_tasks_and_waits_without_live_activity() {
    let mut item = laned("Verify output", "in_progress", 1, "Validation");
    item.assigned_to = Some("fox".into());
    for phase in [
        "running",
        "running_tool",
        "thinking",
        "streaming",
        "waiting",
    ] {
        let mut worker = agent("fox", "running", None, Some(12));
        worker.live_status = Some(crate::protocol::SwarmLiveStatus {
            phase: phase.into(),
            elapsed_ms: 12_000,
            tool_name: Some("bash".into()),
            tool_intent: Some("Inspect generated artifact".into()),
            ..Default::default()
        });
        if phase == "waiting" {
            worker.wait_reason = Some("Waiting for background task".into());
        }
        let rows = render(&[item.clone()], std::slice::from_ref(&worker), 180);
        let lane = &rows[1];
        let pip = if phase == "waiting" {
            "●"
        } else {
            LIVE_DOT_SENTINEL
        };
        assert!(lane.trim_start().starts_with(pip), "{phase}: {lane}");
        assert_eq!(
            lane.matches(LIVE_DOT_SENTINEL).count(),
            usize::from(phase != "waiting"),
            "one task progress indicator: {phase}: {lane}"
        );
        if matches!(phase, "running" | "running_tool") {
            assert!(
                !lane.contains("Inspect generated artifact") && lane.contains("Verify output"),
                "{phase}: {lane}"
            );
        }
        if phase == "waiting" {
            assert!(lane.contains("Waiting for background task"), "{lane}");
            assert!(
                !lane.contains("Inspect generated artifact"),
                "stale intent: {lane}"
            );
        }
        for width in 0..120 {
            assert_fits(
                &render(&[item.clone()], std::slice::from_ref(&worker), width),
                width,
            );
        }
    }
}

#[test]
fn pinned_lane_does_not_replace_task_title_with_tool_intent() {
    let mut item = laned("Verify output", "in_progress", 1, "Validation");
    item.assigned_to = Some("fox".into());
    let mut worker = agent("fox", "running", None, Some(12));
    worker.live_status = Some(crate::protocol::SwarmLiveStatus {
        phase: "running_tool".into(),
        tool_name: Some("bash".into()),
        tool_intent: Some("Inspect\n  generated\t界 artifact".into()),
        ..Default::default()
    });
    let rows = render(&[item.clone()], std::slice::from_ref(&worker), 180);
    assert!(
        !rows[1].contains("Inspect generated 界 artifact") && rows[1].contains("Verify output"),
        "{rows:?}"
    );
    worker.live_status.as_mut().unwrap().tool_intent = Some("Inspect 界 artifact ".repeat(100));
    for width in 0..180 {
        let rows = render(&[item.clone()], std::slice::from_ref(&worker), width);
        assert_fits(&rows, width);
        assert!(
            rows.iter()
                .all(|row| !row.contains('\n') && !row.contains('\t'))
        );
        if width >= 120 {
            assert!(
                !rows[1].contains("Inspect 界 artifact"),
                "{width}: {rows:?}"
            );
            assert!(!rows[1].contains('│'), "{width}: {rows:?}");
            assert!(rows[1].contains("Verify output"), "{width}: {rows:?}");
        }
    }
}

#[test]
fn pinned_worker_keeps_task_progress_without_live_activity_or_quiet_age() {
    let agents = vec![
        agent("fox", "running", Some("justrust test"), Some(12)),
        agent("sheep", "completed", None, Some(300)),
    ];
    let rows = render(&live_lane_todos(), &agents, 120);
    let parser = rows.iter().find(|r| r.contains("parser")).unwrap();
    assert!(
        parser.trim_start().starts_with("●") && parser.contains(LIVE_DOT_SENTINEL),
        "{rows:?}"
    );
    assert!(
        parser.contains("Update callers") && !parser.contains("justrust test"),
        "{rows:?}"
    );
    assert!(
        !rows
            .iter()
            .find(|r| r.contains("ui 🐑"))
            .unwrap()
            .contains(LIVE_DOT_SENTINEL),
        "finished lane does not spin: {rows:?}"
    );

    // The placeholder is swapped for a spinner frame on draw.
    crate::tui::markdown::set_center_code_blocks(false);
    let payload = serde_json::json!({
        "todos": live_lane_todos(), "plan": {}, "goals": [], "agents": agents
    });
    let msg = DisplayMessage::todos(payload.to_string());
    let mut lines = render_pinned_todos_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    animate_lane_spinners(&mut lines);
    let text: String = lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
        .collect();
    assert!(!text.contains(LIVE_DOT_SENTINEL), "sentinel replaced");

    // Agent age stays in the footer even when a worker has been quiet.
    let quiet = vec![agent("fox", "running", Some("justrust test"), Some(200))];
    let rows = render(&live_lane_todos(), &quiet, 120);
    assert!(
        rows.iter()
            .all(|r| !r.contains("justrust test") && !r.contains("quiet 3m"))
            && rows.iter().any(|r| r.contains("Update callers")),
        "{rows:?}"
    );
}
