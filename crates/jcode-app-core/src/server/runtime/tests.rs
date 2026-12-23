// Purpose: Check that shutdown releases resources held by outstanding connection tasks.
// Invariants: Join cancelled tasks before returning and refuse later spawns on the same scope.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime/tests.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::RuntimeTaskScope;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn runtime_task_scope_cancels_and_joins_owned_tasks() {
    let scope = RuntimeTaskScope::default();
    let dropped = Arc::new(AtomicBool::new(false));
    let task_dropped = Arc::clone(&dropped);

    assert!(
        scope
            .spawn(move |cancellation| async move {
                let _drop_flag = DropFlag(task_dropped);
                cancellation.cancelled().await;
            })
            .await
    );
    assert_eq!(scope.task_count().await, 1);

    tokio::time::timeout(Duration::from_secs(1), scope.shutdown())
        .await
        .expect("runtime task scope should join cancelled tasks");

    assert!(dropped.load(Ordering::SeqCst));
    assert_eq!(scope.task_count().await, 0);
    assert!(
        !scope
            .spawn(|_| async { panic!("task spawned after shutdown") })
            .await
    );
}
