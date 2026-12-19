// Purpose: Render, update and expire background activity in the pinned band.
// Invariants: Keep running tasks, preserve known progress across indeterminate updates and remove stale completed rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card/background_rows.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

#[test]
fn background_tasks_render_once_in_the_pinned_band_not_the_overview() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let mut app = create_test_app();
    app.session.short_name = Some("test".to_string());
    app.push_display_message(DisplayMessage::assistant("ordinary transcript content"));
    app.upsert_running_background_task("running".to_string(), "cargo test".to_string(), Some(42.0));
    app.finish_background_task(
        "failed".to_string(),
        "integration tests".to_string(),
        crate::tui::BackgroundTaskRowStatus::Failed,
    );

    assert!(
        crate::tui::TuiState::info_widget_data(&app)
            .background_info
            .is_none()
    );
    assert_eq!(
        app.background_task_rows_ref()
            .iter()
            .map(|row| row.task_id.as_str())
            .collect::<Vec<_>>(),
        vec!["running", "failed"]
    );

    let backend = ratatui::backend::TestBackend::new(80, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        rendered.contains(" bg cargo test") && rendered.contains(" bg integration tests"),
        "background tasks must retain the fork's compact pinned rows:\n{rendered}"
    );
    assert_eq!(rendered.matches(" bg cargo test").count(), 1, "{rendered}");
    assert_eq!(
        rendered.matches(" bg integration tests").count(),
        1,
        "{rendered}"
    );
    assert!(!rendered.contains("Background task started"));
    assert!(!rendered.contains("Background task progress"));
    assert!(!rendered.contains("Background task completed"));
}

#[test]
fn background_task_rows_retain_the_most_recently_active_tasks() {
    let mut app = create_test_app();
    let done = crate::tui::BackgroundTaskRowStatus::Completed;
    for i in 0..10 {
        app.finish_background_task(format!("t{i}"), format!("task {i}"), done);
    }
    app.upsert_running_background_task("t0".to_string(), "task 0 again".to_string(), Some(50.0));

    let ids = app
        .background_task_rows_ref()
        .iter()
        .map(|row| row.task_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 8);
    assert_eq!(ids.last(), Some(&"t0"));
    assert!(!ids.contains(&"t1") && !ids.contains(&"t2"));
}

#[test]
fn background_task_rows_never_evict_running_tasks() {
    let mut app = create_test_app();
    for i in 0..9 {
        app.upsert_running_background_task(format!("r{i}"), format!("sleep {i}"), None);
    }
    assert_eq!(app.background_task_rows_ref().len(), 9);
    assert_eq!(app.background_task_rows_ref()[0].task_id, "r0");

    // Finished rows past the cap go, oldest first.
    let done = crate::tui::BackgroundTaskRowStatus::Completed;
    app.finish_background_task("r0".to_string(), "sleep 0".to_string(), done);
    let ids = app
        .background_task_rows_ref()
        .iter()
        .map(|row| row.task_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8"]);
}

#[test]
fn indeterminate_background_update_preserves_last_known_percent() {
    let mut app = create_test_app();
    app.upsert_running_background_task("build".to_string(), "cargo build".to_string(), Some(42.0));

    // A later phase-only parser update carries no percentage. It should update
    // activity/label state without resetting the visible bar to zero.
    app.upsert_running_background_task("build".to_string(), "Compiling jcode".to_string(), None);

    let row = app
        .background_task_rows_ref()
        .iter()
        .find(|row| row.task_id == "build")
        .expect("background row should remain present");
    assert_eq!(row.percent, Some(42.0));
    assert_eq!(row.label, "Compiling jcode");
}

#[test]
fn completed_background_tasks_clear_after_they_stop_being_relevant() {
    let mut app = create_test_app();
    app.finish_background_task(
        "failed".to_string(),
        "integration tests".to_string(),
        crate::tui::BackgroundTaskRowStatus::Failed,
    );
    app.upsert_running_background_task("running".to_string(), "cargo test".to_string(), None);
    app.finish_background_task(
        "done".to_string(),
        "release build".to_string(),
        crate::tui::BackgroundTaskRowStatus::Completed,
    );

    app.background_task_rows
        .iter_mut()
        .find(|row| row.task_id == "done")
        .unwrap()
        .completed_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(13));

    assert!(app.prune_irrelevant_background_tasks());
    assert_eq!(
        app.background_task_rows_ref()
            .iter()
            .map(|row| row.task_id.as_str())
            .collect::<Vec<_>>(),
        vec!["failed", "running"],
        "completed tasks expire, failed tasks stay until acted on"
    );
    assert!(!app.prune_irrelevant_background_tasks());
}
