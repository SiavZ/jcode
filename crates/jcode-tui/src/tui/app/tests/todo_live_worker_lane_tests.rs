// Purpose: retain bounded pinned todo cards and live worker lane ownership.
// Invariants: Rows fit the cell budget, expanded lists scroll and plan details preserve background task visibility.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_live_worker_lane_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn expanded_pinned_todo_band_scrolls_when_taller_than_budget() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.pinned_todos_expanded = true;
    let todos: Vec<_> = (0..40)
        .map(|i| pinned_band_todo(&format!("t{i}"), &format!("Task number {i}"), "pending"))
        .collect();
    app.pinned_todos_payload = Some(serde_json::json!({ "todos": todos }).to_string());
    crate::tui::ui::viewport::reset_pinned_todo_scroll();

    let (lines, control) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 80, 30);
    assert!(
        lines.len() <= 20,
        "expanded band is bounded: {}",
        lines.len()
    );
    assert!(
        lines[control.expect("collapse control")]
            .to_string()
            .contains("scroll")
    );
    crate::tui::ui::viewport::publish_pinned_todo_scroll_for_test();
    assert!(crate::tui::ui::viewport::scroll_pinned_todos(3));
    let (scrolled, _) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 80, 30);
    assert_ne!(lines[1].to_string(), scrolled[1].to_string());
    crate::tui::ui::viewport::reset_pinned_todo_scroll();
}

// ---- Live-session worker-lane paths (regression: subagent todo parity) ----

/// A worker-owned lane dispatched by the server (runtime path: lane_dispatch
/// spawns a swarm worker and persists `assigned_to`; the client learns about
/// both via the pushed Todos snapshot and SwarmStatus members) must surface in
/// the pinned band payload with the dispatched worker attached as an agent.
#[test]
fn live_worker_lane_push_updates_pinned_band_with_worker_chip() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("live-worker-lane".into());

    let todos = serde_json::json!([
        {"id":"t1", "content":"step one", "status":"in_progress", "priority":"high",
         "stage":1, "group":"demo", "lane_owner":"worker", "assigned_to":"worker-1"},
        {"id":"t2", "content":"step two", "status":"pending", "priority":"high",
         "stage":1, "group":"demo", "lane_owner":"worker"}
    ]);
    app.receive_remote_todos(
        "live-worker-lane".into(),
        serde_json::json!({"todos": todos, "plan": {}, "goals": []}).to_string(),
    );
    // Worker status arrives separately (SwarmStatus). No members yet: the
    // pinned payload must still exist and expose the lane.
    let payload = app
        .pinned_todos_payload_ref()
        .expect("live worker lane pins the band")
        .to_string();
    assert!(payload.contains("step one"));
    assert!(payload.contains("demo"));

    // A running dispatched worker now reports in. The pinned payload refresh
    // must attach the agent (chip in the lane header) rather than dropping it.
    let member: crate::protocol::SwarmMemberStatus = serde_json::from_value(serde_json::json!({
        "session_id": "worker-1", "friendly_name": "skunk", "status": "running",
        "task_label": "step one"
    }))
    .unwrap();
    app.remote_swarm_members = vec![member];
    app.remote_swarm_members_received_at = Some(std::time::Instant::now());
    app.refresh_pinned_todos_now();
    let payload = app
        .pinned_todos_payload_ref()
        .expect("payload retained after members arrive")
        .to_string();
    assert!(
        payload.contains("\"agents\""),
        "pinned payload must carry the dispatched worker: {payload}"
    );
    assert!(payload.contains("worker-1"));
}

/// The pinned band built from the live worker-lane payload obeys the TUI chrome
/// rules at realistic viewport sizes: every card row stays within the width.
#[test]
fn live_worker_lane_pinned_band_rows_fit_and_count() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("live-worker-lane-widths".into());
    let member: crate::protocol::SwarmMemberStatus = serde_json::from_value(serde_json::json!({
        "session_id": "worker-1", "friendly_name": "skunk", "status": "running",
        "task_label": "step one"
    }))
    .unwrap();
    app.remote_swarm_members = vec![member];
    app.receive_remote_todos(
        "live-worker-lane-widths".into(),
        serde_json::json!({"todos": [
            {"id":"t1", "content":"step one", "status":"in_progress", "priority":"high",
             "stage":1, "group":"demo", "lane_owner":"worker", "assigned_to":"worker-1"},
            {"id":"t2", "content":"step two", "status":"pending", "priority":"high",
             "stage":1, "group":"demo", "lane_owner":"worker"}
        ], "plan": {}, "goals": []})
        .to_string(),
    );
    let payload = app
        .pinned_todos_payload_ref()
        .expect("live worker lane pins the band");
    for width in [40u16, 60, 80, 100] {
        let (lines, _) = crate::tui::ui::viewport::pinned_todo_band_lines_for_payload(
            Some(payload),
            false,
            crate::config::DiffDisplayMode::Off,
            width,
            30,
        );
        assert!(
            lines.iter().all(|line| line.width() <= usize::from(width)),
            "band row overflows {width} cols"
        );
    }
    // Counts come from the pushed snapshot only: 0 of 2 complete.
    let (done, total) =
        crate::tui::ui::messages_test_hooks::todo_payload_counts(payload).expect("counts");
    assert_eq!((done, total), (0, 2));
}

#[test]
fn plan_bottleneck_survives_modular_pinned_band_and_fits_cell_budget() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.pinned_todos_payload = Some(
        serde_json::json!({"todos": [
            pinned_band_todo("task", "Task with work remaining", "pending")
        ]})
        .to_string(),
    );
    app.pinned_plan_balance_row = Some("編译器👩‍💻 lane has work remaining".into());
    for width in [16, 24, 40, 100] {
        let (lines, _) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, width, 30);
        assert!(lines.iter().all(|line| line.width() <= usize::from(width)));
        assert!(lines.len() <= 30);
        if width == 100 {
            assert!(
                lines
                    .iter()
                    .any(|line| line.to_string().contains("Plan bottleneck"))
            );
        }
    }
    let payload = app.pinned_todos_payload.clone();
    {
        let _disabled = jcode_env::EnvVarGuard::set("JCODE_PIN_TODOS", "0");
        crate::config::invalidate_config_cache();
        assert!(
            crate::tui::ui::viewport::pinned_todo_band_lines(&app, 100, 30)
                .0
                .is_empty()
        );
    }
    crate::config::invalidate_config_cache();
    for invalid in ["{", r#"{"todos":[]}"#] {
        app.pinned_todos_payload = Some(invalid.into());
        assert!(
            !crate::tui::ui::viewport::pinned_todo_band_lines(&app, 100, 30)
                .0
                .iter()
                .any(|line| line.to_string().contains("Plan bottleneck"))
        );
    }
    app.pinned_todos_payload = payload;
    app.background_task_rows = (0..3)
        .map(|id| crate::tui::BackgroundTaskRow {
            task_id: format!("task-{id}"),
            label: format!("retained task {id}"),
            percent: None,
            status: crate::tui::BackgroundTaskRowStatus::Running,
            completed_at: None,
        })
        .collect();
    for height in [3, 4, 5, 6, 8] {
        let with_plan = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 100, height).0;
        let balance = app.pinned_plan_balance_row.take();
        let without_plan = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 100, height).0;
        app.pinned_plan_balance_row = balance;
        assert!(with_plan.len() <= usize::from(height).max(without_plan.len()));
        for id in 0..3 {
            assert_eq!(
                with_plan
                    .iter()
                    .any(|line| line.to_string().contains(&format!("retained task {id}"))),
                without_plan
                    .iter()
                    .any(|line| line.to_string().contains(&format!("retained task {id}")))
            );
        }
    }
    app.background_task_rows.clear();
    app.pinned_todos_payload = None;
    assert!(
        crate::tui::ui::viewport::pinned_todo_band_lines(&app, 100, 30)
            .0
            .is_empty()
    );
}
