// Purpose: Verify a native full-list rewrite updates persisted todos and connected session subscribers.
// Invariants: Leave ordinary session tasks open when unmirrored worker completion runs.
// Outbound module/file tree:
// crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;
use serde_json::json;

#[test]
fn native_todos_persist_and_publish_for_a_session_without_a_worker_lane() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", home.path());
    let session = "native-todo-normal-session";
    let seed = TodoItem {
        id: "jcode-owned".into(),
        content: "Keep the existing plan".into(),
        status: "pending".into(),
        group: Some("upstream".into()),
        ..Default::default()
    };
    save_todos(session, std::slice::from_ref(&seed)).unwrap();
    let mut updates = crate::bus::Bus::global().subscribe();
    let input = json!({"todos":[{"content":"Native task","status":"in_progress"}]});

    mirror_native_todo_write(session, &input).unwrap();
    let first = load_todos(session).unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0], seed);
    assert_eq!(first[1].content, "Native task");
    assert_eq!(first[1].status, "in_progress");
    let mut published = false;
    while let Ok(event) = updates.try_recv() {
        if let crate::bus::BusEvent::TodoUpdated(update) = event
            && update.session_id == session
        {
            assert_eq!(update.todos, first);
            published = true;
        }
    }
    assert!(
        published,
        "the pinned and remote views need the update event"
    );

    complete_unmirrored_worker_lane(session).unwrap();
    assert_eq!(load_todos(session).unwrap(), first);
    mirror_native_todo_write(session, &json!({"todos":[]})).unwrap();
    assert_eq!(load_todos(session).unwrap(), vec![seed]);

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}
