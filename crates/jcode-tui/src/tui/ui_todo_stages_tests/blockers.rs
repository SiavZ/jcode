// Purpose: Check that blockers, waits and finished todos are not shown as live work.
// Invariants: A blocked todo wins over a live worker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages_tests/blockers.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_heading.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_row.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/lane_status.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_blocked.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
use super::*;

#[test]
fn self_ownership_does_not_override_blocked_or_finished_states() {
    let mut local = assigned(todo("local", "Local task", "completed", Some(1)), "@self");
    assert_eq!(todo_pip_status(&local), "completed");
    assert!(lane_agent_chip(&[&local], &[]).0.is_empty());
    local.status = "in_progress".into();
    local.blocked_by.push("dependency".into());
    assert_eq!(todo_pip_status(&local), "blocked");
    assert!(lane_agent_chip(&[&local], &[]).0.is_empty());
}

#[test]
fn mixed_complete_blocker_lane_keeps_independent_peer_visible() {
    let mut paused = assigned(todo("paused", "Approve", "in_progress", Some(1)), "fox");
    paused.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Owner only".into(),
    });
    let active = assigned(todo("active", "Test", "in_progress", Some(1)), "wolf");
    let workers = [
        agent("fox", "running", Some("Paused operation"), Some(1)),
        agent("wolf", "running", Some("Run tests"), Some(2)),
    ];
    let mut lines = Vec::new();
    push_lane_status_lines(&mut lines, &[&paused, &active], &workers, "", 160);
    assert_eq!(lines.len(), 1);
    let text = lines[0].to_string();
    assert!(text.contains("working"), "{text}");
    assert!(!text.contains("Paused operation") && !text.contains('🦊'));
    assert!(text.contains(LIVE_DOT_SENTINEL));
    for width in 0..80 {
        let mut lines = Vec::new();
        push_lane_status_lines(&mut lines, &[&paused, &active], &workers, "", width);
        assert!(lines.iter().all(|line| line.width() <= width));
    }
}

#[test]
fn complete_blocker_overrides_live_workers_and_has_two_cell_phase_and_lane_pips() {
    let mut item = assigned(
        todo("action", "Authorize 界", "in_progress", Some(1)),
        "fox",
    );
    item.group = Some("Setup".into());
    item.blocked_by = vec!["dependency".into()];
    item.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Only the account owner can approve access".into(),
    });
    let mut worker = agent("fox", "running", Some("Working"), Some(1));
    worker.todo_statuses = vec!["in_progress".into(), "pending".into()];
    let workers = [worker];
    assert_eq!(pip_span(&item).content, "✋");
    assert_eq!(pip_span(&item).width(), 2);
    let statuses = lane_item_statuses(&[&item], &workers);
    assert_eq!(statuses, vec![("requires_user_auth", false)]);
    let strip = lane_strip_spans(&statuses, 2);
    assert_eq!(strip[0].content, "✋");
    assert_eq!(width_of(&strip), 4);
    let label = Line::from(blocked_phase_spans(&[&item], &workers)).to_string();
    assert!(
        label.is_empty(),
        "blocked state already appears in the phase pips"
    );
    let note = Line::from(lane_note_spans(&[&item], &workers)).to_string();
    assert_eq!(note, "Needs your login");
    for width in 0..120 {
        let mut pips = Vec::new();
        push_stage_pips(&mut pips, &[&item], width);
        assert!(width_of(&pips) <= width);
        for row in render(&[item.clone()], &workers, width as u16) {
            assert!(row.width() <= width, "{width}: {row:?}");
            assert!(!row.contains(LIVE_DOT_SENTINEL));
        }
    }
    item.requires_user_auth = None;
    assert_eq!(todo_pip_status(&item), "blocked");
    item.blocked_by.clear();
    assert_eq!(lane_item_statuses(&[&item], &workers).len(), 2);
}

#[test]
fn complete_blocker_requires_reason_and_never_marks_terminal_todos() {
    let mut item = todo("1", "Activation", "pending", Some(1));
    for (reason, marked) in [("Owner only", true), (" ", false), ("\n", false)] {
        item.requires_user_auth = Some(crate::todo::TodoUserAuth {
            reason: reason.into(),
        });
        assert_eq!(pip_span(&item).content == "✋", marked);
    }
    item.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Owner only".into(),
    });
    for status in ["completed", "cancelled"] {
        item.status = status.into();
        assert_ne!(pip_span(&item).content, "✋");
        assert!(blocked_phase_spans(&[&item], &[]).is_empty());
        assert!(
            !Line::from(lane_note_spans(&[&item], &[]))
                .to_string()
                .contains("Needs your login")
        );
    }
}

#[test]
fn blocked_todos_have_distinct_phase_and_lane_pips() {
    let mut item = todo("1", "Activation", "pending", Some(2));
    item.group = Some("activation".into());
    item.blocked_by = vec!["dependency".into()];
    assert_eq!(pip_span(&item).content, "⊘");
    let statuses = lane_item_statuses(&[&item], &[]);
    assert_eq!(statuses, vec![("blocked", false)]);
    assert_eq!(lane_strip_spans(&statuses, 1)[0].content, "⊘");
    let mut header = Vec::new();
    push_stage_pips(&mut header, &[&item], 80);
    assert!(Line::from(header).to_string().contains('⊘'));
    for width in 1..80 {
        for row in render(&[item.clone()], &[], width) {
            assert!(row.width() <= usize::from(width), "{width}: {row:?}");
        }
    }
    for status in ["completed", "cancelled"] {
        item.status = status.into();
        assert_ne!(pip_span(&item).content, "⊘");
        assert_ne!(lane_item_statuses(&[&item], &[])[0].0, "blocked");
    }
}

#[test]
fn blocked_marker_overrides_live_worker_and_clears_with_the_dependency() {
    let mut item = assigned(todo("1", "Activation", "in_progress", Some(1)), "fox");
    item.blocked_by = vec!["dependency".into()];
    let mut worker = agent("fox", "running", Some("Working"), Some(1));
    worker.todo_statuses = vec!["in_progress".into(), "pending".into()];
    let workers = [worker];
    let statuses = lane_item_statuses(&[&item], &workers);
    assert_eq!(statuses, vec![("blocked", false)]);
    let strip = lane_strip_spans(&statuses, 2);
    assert_eq!(strip[0].content, "⊘");
    assert_eq!(strip[0].style.fg, Some(rgb(225, 165, 90)));
    assert!(!Line::from(strip).to_string().contains(LIVE_DOT_SENTINEL));

    // A todo that is only waiting on a task is not blocked work.
    item.blocked_by.clear();
    item.waiting_on = vec!["build".into()];
    item.waiting_reason = Some("Build still running".into());
    assert_eq!(todo_pip_status(&item), "in_progress");
    assert_eq!(lane_item_statuses(&[&item], &workers).len(), 2);
    assert_ne!(pip_span(&item).content, "⊘");
}

#[test]
fn explicit_waits_show_clock_reason_and_age_without_busy_or_quiet_indicators() {
    let member: crate::protocol::SwarmMemberStatus = serde_json::from_value(serde_json::json!({
        "session_id": "session_fox_1700000000", "friendly_name": "fox", "status": "running",
        "runtime": {"wait_reason": "Waiting for build task", "wait_age_secs": 185,
                    "activity_age_secs": 300, "todo_statuses": ["in_progress", "pending"]}
    }))
    .unwrap();
    let worker = TodoCardAgent::from_member(&member);
    assert_eq!(worker.status, "waiting");
    for (stage, group) in [
        (None, None),
        (None, Some("Build")),
        (Some(1), Some("Build")),
    ] {
        let mut item = assigned(todo("1", "Build project", "in_progress", stage), "fox");
        item.group = group.map(str::to_string);
        let text = render(&[item.clone()], std::slice::from_ref(&worker), 160).join("\n");
        assert!(text.contains("◷"), "{text}");
        assert!(text.contains("Waiting for build task · 3m"), "{text}");
        assert!(!text.contains("quiet"), "{text}");
        assert!(!text.contains(LIVE_DOT_SENTINEL), "{text}");
        for width in 1..80 {
            for row in render(&[item.clone()], std::slice::from_ref(&worker), width) {
                assert!(row.width() <= usize::from(width), "width {width}: {row:?}");
            }
        }
    }
}

#[test]
fn wait_snapshot_clears_and_does_not_override_terminal_or_blocked_status() {
    let mut member: crate::protocol::SwarmMemberStatus =
        serde_json::from_value(serde_json::json!({
            "session_id": "worker", "status": "running",
            "runtime": {"wait_reason": "Waiting for task", "wait_age_secs": 5}
        }))
        .unwrap();
    assert_eq!(TodoCardAgent::from_member(&member).status, "waiting");
    for status in ["failed", "completed", "stopped", "blocked"] {
        member.status = status.into();
        assert_eq!(TodoCardAgent::from_member(&member).status, status);
    }
    member.status = "running".into();
    member.runtime.wait_reason = None;
    member.runtime.wait_age_secs = None;
    let worker = TodoCardAgent::from_member(&member);
    assert_eq!(worker.status, "running");
    assert!(worker.wait_reason.is_none());
    assert!(worker.wait_age_secs.is_none());
}
