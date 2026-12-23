// Purpose: Check lane seeding, worker briefs, status reconciliation and collisions between todo IDs.
// Invariants: Preserve unrelated tasks and keep repeated reconciliation idempotent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn details_reach_the_matching_todo_only() {
    let mut todos = vec![todo("a", "pending", None), todo("b", "pending", None)];
    todos[0].details = Some("  Edit src/x.rs; keep API stable.  ".into());
    assert_eq!(
        details_for(&mut todos, "a", "task a").as_deref(),
        Some("Edit src/x.rs; keep API stable.")
    );
    assert_eq!(details_for(&mut todos, "b", "task b"), None);
    todos[1].details = Some("   ".into());
    assert_eq!(details_for(&mut todos, "b", "task b"), None);
}

#[test]
fn plain_plan_items_keep_details_brief() {
    let mut todos = vec![todo("plain", "pending", None)];
    todos[0].details = Some("Edit src/a.rs only.".into());
    assert!(!is_lane_task("plain"));
    assert_eq!(
        details_for(&mut todos, "plain", "task plain").as_deref(),
        Some("Edit src/a.rs only.")
    );
}

#[test]
fn assignment_matches_by_id_then_content() {
    let mut todos = vec![todo("a", "pending", None), todo("b", "pending", None)];
    assert!(apply_assignment(&mut todos, "a", "task a", "session_fox_1"));
    assert_eq!(todos[0].assigned_to.as_deref(), Some("session_fox_1"));
    assert_eq!(todos[0].status, "in_progress");

    assert!(apply_assignment(
        &mut todos,
        "plan-7",
        "  Task   B ",
        "session_ox_2"
    ));
    assert_eq!(todos[1].assigned_to.as_deref(), Some("session_ox_2"));
    assert!(!apply_assignment(
        &mut todos,
        "zzz",
        "nothing",
        "session_ox_2"
    ));
}

#[test]
fn only_success_completes_the_todo() {
    let mut todos = vec![todo("a", "in_progress", None)];
    assert!(!apply_task_status(&mut todos, "a", "task a", "failed"));
    assert_eq!(todos[0].status, "in_progress");
    assert!(apply_task_status(&mut todos, "a", "task a", "done"));
    assert_eq!(todos[0].status, "completed");
}

#[test]
fn plan_reconcile_links_lanes_and_completes_idempotently() {
    let mut todos = vec![
        laned("p1", 1, "parser"),
        laned("p2", 1, "parser"),
        laned("u1", 1, "ui"),
    ];
    let mut items = plan_items_from_todos(&todos);
    items[0].assigned_to = Some("session_fox_1".into());
    items[0].status = "done".into();
    items[1].assigned_to = Some("session_ox_2".into());
    items[1].status = "running".into();
    assert!(apply_plan(&mut todos, &items));
    // A finished lane completes every todo in it, owned by one worker.
    assert_eq!(todos[0].status, "completed");
    assert_eq!(todos[1].status, "completed");
    assert_eq!(todos[0].assigned_to.as_deref(), Some("session_fox_1"));
    assert_eq!(todos[1].assigned_to.as_deref(), Some("session_fox_1"));
    // A running lane's status is driven by the worker's own todo list,
    // so assignment only records the owner.
    assert_eq!(todos[2].status, "pending");
    assert_eq!(todos[2].assigned_to.as_deref(), Some("session_ox_2"));
    assert!(!apply_plan(&mut todos, &items), "second pass is a no-op");
}

#[test]
fn flat_plan_hands_self_or_previous_worker_assignment_to_exact_worker() {
    for owner in ["@self", "session_previous_worker"] {
        let mut todos = vec![todo("a", "in_progress", None)];
        todos[0].assigned_to = Some(owner.into());
        let item = PlanItem {
            id: "a".into(),
            content: "task a".into(),
            status: "running".into(),
            priority: "high".into(),
            subsystem: None,
            file_scope: vec![],
            blocked_by: vec![],
            assigned_to: Some("session_next_worker".into()),
        };

        assert!(
            apply_plan(&mut todos, std::slice::from_ref(&item)),
            "{owner}"
        );
        assert_eq!(todos[0].assigned_to.as_deref(), Some("session_next_worker"));
        assert_eq!(todos[0].status, "in_progress");
        assert!(
            !apply_plan(&mut todos, &[item]),
            "an exact worker match must be a no-op"
        );
    }
}

#[test]
fn lane_plan_hands_self_assignment_to_worker_without_changing_statuses() {
    let mut todos = vec![laned("p1", 1, "parser"), laned("p2", 1, "parser")];
    todos[0].status = "in_progress".into();
    todos[0].assigned_to = Some("@self".into());
    todos[1].assigned_to = Some("session_worker".into());
    let mut items = plan_items_from_todos(&todos);
    items[0].assigned_to = Some("session_worker".into());
    items[0].status = "running".into();

    assert!(apply_plan(&mut todos, &items));
    assert!(
        todos
            .iter()
            .all(|todo| todo.assigned_to.as_deref() == Some("session_worker"))
    );
    assert_eq!(todos[0].status, "in_progress");
    assert_eq!(todos[1].status, "pending");
    assert!(!apply_plan(&mut todos, &items));
}

#[test]
fn lane_plan_resyncs_from_todos_keeping_running_state() {
    let mut todos = vec![laned("p1", 1, "parser"), laned("u1", 1, "ui")];
    let mut plan = plan_items_from_todos(&todos);
    plan[0].status = "running".into();
    plan[0].assigned_to = Some("session_fox_1".into());
    // A lane added mid-run shows up; the running lane keeps its state.
    todos.push(laned("d1", 1, "docs"));
    let next = resync_lane_plan(&todos, &plan).expect("plan changed");
    let ids: Vec<&str> = next.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["lane:1:parser", "lane:1:ui", "lane:1:docs"]);
    assert_eq!(next[0].status, "running");
    assert_eq!(next[0].assigned_to.as_deref(), Some("session_fox_1"));
    // Same todos again: nothing to do.
    assert_eq!(resync_lane_plan(&todos, &next), None);
    // A finished lane leaving the open todos is kept as done.
    let mut done = next.clone();
    done[1].status = "done".into();
    todos.retain(|t| t.id != "u1");
    let after = resync_lane_plan(&todos, &done).expect("plan changed");
    assert!(
        after
            .iter()
            .any(|i| i.id == "lane:1:ui" && i.status == "done")
    );
    // Hand-written plans are left alone.
    let mut hand = plan.clone();
    hand[0].id = "custom".into();
    assert_eq!(resync_lane_plan(&todos, &hand), None);
}

#[test]
fn spawn_lane_message_starts_without_a_duplicate_prompt() {
    let brief = lane_brief(&[laned("p1", 1, "parser")]);
    let startup = spawn_lane_message(None, &brief);
    assert!(startup.starts_with("Begin your assigned todo lane."));
    assert!(startup.contains("task p1"));
    assert_eq!(startup, spawn_lane_message(Some("  "), &brief));
    let startup = spawn_lane_message(Some("Extra context"), &brief);
    assert!(startup.starts_with("Extra context\n\nAuthoritative assigned todo lane:"));
    assert!(startup.ends_with(&brief));
}

#[test]
fn spawn_lane_seeding_persists_only_the_explicit_phase_lane() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    crate::todo::save_todos(
        "spawn-coordinator",
        &[
            laned("p1", 1, "parser"),
            laned("p2", 1, "parser"),
            laned("later", 2, "parser"),
        ],
    )
    .unwrap();
    let brief = seed_spawn_lane("spawn-coordinator", "spawn-worker", "lane:1:parser").unwrap();
    let seeded = crate::todo::load_todos("spawn-worker").unwrap();
    assert_eq!(seeded.len(), 2);
    assert!(brief.contains("task p1"));
    assert!(!brief.contains("task later"));
    let coordinator = crate::todo::load_todos("spawn-coordinator").unwrap();
    assert_eq!(coordinator[0].assigned_to.as_deref(), Some("spawn-worker"));
    assert_eq!(coordinator[2].assigned_to, None);
    assert!(seed_spawn_lane("spawn-coordinator", "empty-worker", "lane:3:parser").is_err());
    assert!(seed_spawn_lane("spawn-coordinator", "empty-worker", "parser").is_err());
    let mut updated = seeded;
    updated[0].status = "completed".into();
    crate::todo::save_todos("spawn-worker", &updated).unwrap();
    assert_eq!(
        crate::todo::load_todos("spawn-coordinator").unwrap()[0].status,
        "completed"
    );
    assert!(assignment_brief("spawn-coordinator", "lane:1:parser", "").is_some());
    updated[1].status = "completed".into();
    crate::todo::save_todos("spawn-worker", &updated).unwrap();
    assert!(assignment_brief("spawn-coordinator", "lane:1:parser", "").is_none());
    assert!(seed_spawn_lane("spawn-coordinator", "retry", "lane:1:parser").is_err());
    assert!(!crate::todo::todos_exist("retry").unwrap());
    // A directory at the destination forces the atomic todo save to fail.
    std::fs::create_dir(home.path().join("todos/blocked-worker.json")).unwrap();
    let before = crate::todo::load_todos("spawn-coordinator").unwrap();
    assert!(seed_spawn_lane("spawn-coordinator", "blocked-worker", "lane:2:parser").is_err());
    assert_eq!(
        crate::todo::load_todos("spawn-coordinator").unwrap(),
        before
    );
    assert!(
        !home
            .path()
            .join("todos/blocked-worker-lane-links.json")
            .exists()
    );

    seed_spawn_lane("spawn-coordinator", "first", "lane:2:parser").unwrap();
    let mut late = crate::todo::load_todos("first").unwrap();
    assert!(seed_spawn_lane("spawn-coordinator", "blocked-worker", "lane:2:parser").is_err());
    late[0].status = "in_progress".into();
    crate::todo::save_todos("first", &late).unwrap();
    let owner = &crate::todo::load_todos("spawn-coordinator").unwrap()[2];
    assert_eq!(owner.status, "in_progress");
    assert_eq!(owner.assigned_to.as_deref(), Some("first"));
    seed_spawn_lane("spawn-coordinator", "second", "lane:2:parser").unwrap();
    let replaced = crate::todo::load_todos("spawn-coordinator").unwrap();
    assert_eq!(replaced[2].assigned_to.as_deref(), Some("second"));
    late[0].status = "completed".into();
    crate::todo::save_todos("first", &late).unwrap();
    assert_eq!(
        crate::todo::load_todos("spawn-coordinator").unwrap(),
        replaced
    );
    assert_eq!(
        crate::todo::load_todos("second").unwrap()[0].status,
        "in_progress"
    );
    crate::todo::save_todos("second", &late).unwrap();
    assert_eq!(
        crate::todo::load_todos("spawn-coordinator").unwrap()[2].status,
        "completed"
    );
    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn lane_brief_lists_steps_with_details_and_rules() {
    let mut todos = vec![laned("p1", 1, "parser"), laned("p2", 1, "parser")];
    todos[1].details = Some("touch src/lexer.rs".into());
    let lane = crate::todo::stages::lane_todos_for_worker(&todos, "lane:1:parser");
    let brief = lane_brief(&lane);
    assert!(brief.starts_with("Your todo list is this lane"), "{brief}");
    assert!(brief.contains("- [pending] task p1\n"), "{brief}");
    assert!(
        brief.ends_with("- [pending] task p2: touch src/lexer.rs"),
        "{brief}"
    );
}

#[test]
fn colliding_ids_never_touch_an_unrelated_todo() {
    // A hand-proposed plan and the todo list both number from "1".
    let mut todos = vec![TodoItem {
        id: "1".into(),
        content: "write the release notes".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    let item = PlanItem {
        id: "1".into(),
        content: "refactor the parser".into(),
        status: "done".into(),
        priority: "high".into(),
        subsystem: None,
        file_scope: vec![],
        blocked_by: vec![],
        assigned_to: Some("session_fox_1".into()),
    };
    assert!(!apply_plan(&mut todos, &[item]));
    assert_eq!(todos[0].status, "pending");
    assert!(todos[0].assigned_to.is_none());
}

#[test]
fn duplicate_text_prefers_matching_id() {
    let mut todos = vec![todo("a", "pending", None), todo("b", "pending", None)];
    todos[1].content = "task a".into();
    assert!(apply_assignment(&mut todos, "b", "task a", "session_ox_2"));
    assert!(todos[0].assigned_to.is_none());
    assert_eq!(todos[1].assigned_to.as_deref(), Some("session_ox_2"));
}

#[test]
fn edge_inputs_are_noops() {
    assert!(plan_items_from_todos(&[]).is_empty());
    assert!(plan_items_from_todos(&[todo("a", "completed", Some(1))]).is_empty());
    let mut empty: Vec<TodoItem> = vec![];
    assert!(!apply_plan(
        &mut empty,
        &plan_items_from_todos(&[todo("a", "pending", None)])
    ));
    // A completed todo is not reopened or reassigned by a later running item.
    let mut todos = vec![todo("a", "completed", None)];
    let mut items = plan_items_from_todos(&[todo("a", "pending", None)]);
    items[0].status = "running".into();
    items[0].assigned_to = Some("session_fox_1".into());
    apply_plan(&mut todos, &items);
    assert_eq!(todos[0].status, "completed");
}
