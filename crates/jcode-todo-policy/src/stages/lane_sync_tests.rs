// Purpose: Exercise worker seeding, canonicalization, replacement and lane removal.
// Invariants: Preserve ungrouped identity and prevent session-local blockers from crossing the lane boundary.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/stages/lane_sync_tests.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// └── crates/jcode-todo-policy/src/stages/layout.rs
use super::*;

fn item(id: &str, status: &str, stage: Option<u32>, group: Option<&str>) -> TodoItem {
    TodoItem {
        id: id.into(),
        content: format!("task {id}"),
        status: status.into(),
        priority: "high".into(),
        stage,
        group: group.map(str::to_string),
        ..Default::default()
    }
}

fn coordinator() -> Vec<TodoItem> {
    vec![
        item("p1", "pending", Some(1), Some("parser")),
        item("u1", "pending", Some(1), Some("ui")),
        item("p2", "pending", Some(1), Some("parser")),
        item("r1", "pending", Some(2), Some("release")),
    ]
}

fn link() -> LaneLink {
    LaneLink {
        coordinator: "boss".into(),
        worker: "fox".into(),
        lane: "lane:1:parser".into(),
    }
}

#[test]
fn lane_id_covers_grouped_ungrouped_and_unstaged() {
    assert_eq!(
        lane_id(&item("a", "pending", Some(2), Some("ui"))),
        "lane:2:ui"
    );
    assert_eq!(lane_id(&item("b", "pending", None, Some("ui"))), "lane::ui");
    assert_eq!(lane_id(&item("c", "pending", Some(1), None)), "lane:todo:c");
    assert_eq!(
        lane_id(&item("d", "pending", Some(1), Some("   "))),
        "lane:todo:d"
    );
}

#[test]
fn merge_rejects_renaming_an_ungrouped_lane() {
    let coordinator = vec![item("x", "pending", Some(1), None)];
    let link = LaneLink {
        coordinator: "boss".into(),
        worker: "fox".into(),
        lane: "lane:todo:x".into(),
    };
    let worker = vec![item("renamed", "completed", Some(1), None)];
    assert_eq!(merge_worker_lane(&coordinator, &link, &worker), None);
}

#[test]
fn worker_is_seeded_with_exactly_its_lane() {
    let seeded = lane_todos_for_worker(&coordinator(), "lane:1:parser");
    let ids: Vec<&str> = seeded.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p2"]);
    assert!(seeded.iter().all(|t| t.assigned_to.is_none()));
}

#[test]
fn canonical_worker_lane_preserves_unstaged_and_ungrouped_assignments() {
    for group in [Some("parser"), None] {
        let boss = vec![item("p1", "pending", None, group)];
        let link = LaneLink {
            lane: lane_id(&boss[0]),
            ..link()
        };
        let worker = vec![item("p1", "completed", Some(9), Some("renamed"))];
        let canonical = canonicalize_worker_lane(&boss, &link, &worker);
        assert_eq!(canonical[0].stage, None);
        assert_eq!(canonical[0].group.as_deref(), group);
        assert_eq!(canonical[0].status, "completed");
        assert_eq!(canonicalize_worker_lane(&[], &link, &worker), worker);
    }
}

#[test]
fn session_local_dependencies_never_cross_lane_mirrors() {
    let mut boss = coordinator();
    boss[0].waiting_on = vec!["boss-task".into()];
    let mut worker = lane_todos_for_worker(&boss, "lane:1:parser");
    assert!(worker.iter().all(|todo| todo.waiting_on.is_empty()));
    worker[0].waiting_on = vec!["worker-task".into()];
    worker[0].status = "in_progress".into();
    let mut added = item("new", "pending", Some(1), Some("parser"));
    added.waiting_on = vec!["worker-new-task".into()];
    worker.push(added);
    let merged = merge_worker_lane(&boss, &link(), &worker).unwrap();
    assert_eq!(merged[0].waiting_on, vec!["boss-task"]);
    assert!(
        merged
            .iter()
            .find(|todo| todo.id == "new")
            .unwrap()
            .waiting_on
            .is_empty()
    );
    assert_eq!(worker[0].waiting_on, vec!["worker-task"]);
}

#[test]
fn worker_edits_replace_the_lane_in_place() {
    let mut worker = lane_todos_for_worker(&coordinator(), "lane:1:parser");
    worker[0].status = "completed".into();
    worker[1].details = Some("touch src/lexer.rs".into());
    // Split a step and try to escape the lane: both get pinned back.
    let mut extra = item("p3", "pending", Some(9), Some("elsewhere"));
    extra.content = "add lexer tests".into();
    worker.push(extra);
    // Colliding id with another lane gets namespaced.
    worker.push(item("u1", "pending", None, None));
    let merged = merge_worker_lane(&coordinator(), &link(), &worker).unwrap();
    let ids: Vec<&str> = merged.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p2", "p3", "fox:u1", "u1", "r1"]);
    for todo in &merged[..4] {
        assert_eq!(lane_id(todo), "lane:1:parser");
        assert_eq!(todo.assigned_to.as_deref(), Some("fox"));
    }
    assert_eq!(merged[0].status, "completed");
    assert_eq!(merged[1].details.as_deref(), Some("touch src/lexer.rs"));
    assert_eq!(merged[4].assigned_to, None, "other lanes untouched");
    // Same input again is a no-op.
    assert_eq!(merge_worker_lane(&merged, &link(), &worker), None);
}

#[test]
fn removed_items_disappear_and_missing_lane_is_ignored() {
    let mut worker = lane_todos_for_worker(&coordinator(), "lane:1:parser");
    worker.remove(0);
    let merged = merge_worker_lane(&coordinator(), &link(), &worker).unwrap();
    assert!(merged.iter().all(|t| t.id != "p1"));
    let gone = LaneLink {
        lane: "lane:7:nothing".into(),
        ..link()
    };
    assert_eq!(merge_worker_lane(&coordinator(), &gone, &worker), None);
}
