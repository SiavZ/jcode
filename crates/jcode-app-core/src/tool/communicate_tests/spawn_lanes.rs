// Purpose: Check that spawn lanes are prepared under the coordinator's todo lock, so parallel spawns and edits keep sibling lanes and worker progress.
// Invariants: Concurrent spawns never drop a sibling lane, a spawn refreshes only its own worker, and an unreadable plan or ownership file is never replaced.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate_tests/spawn_lanes.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn parallel_spawn_lanes_preserve_siblings_and_bidirectional_progress() {
    use crate::server::swarm_todo_link::seed_spawn_lane;
    use crate::todo::{load_todos, save_todos};

    const COORD: &str = "ParallelLaneRegression-coordinator";
    const N: usize = 4;
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let label = |i| format!("ParallelLaneRegression-{i}");
    let worker = |i| format!("ParallelLaneRegression-worker-{i}");
    let tasks = |i| {
        [
            format!("{} first", label(i)),
            format!("{} second", label(i)),
        ]
    };

    fn wave<T: Send>(run: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let start = std::sync::Barrier::new(N);
        std::thread::scope(|scope| {
            let (start, run) = (&start, &run);
            let handles: Vec<_> = (0..N)
                .map(|i| {
                    scope.spawn(move || {
                        start.wait();
                        run(i)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    }

    let lanes = wave(|i| {
        let (lane, count) =
            super::super::prepare_spawn_lane(COORD, &label(i), Some(1), None, &tasks(i)).unwrap();
        assert_eq!(count, 2);
        assert_eq!(lane, format!("lane:1:{}", label(i)));
        lane
    });
    wave(|i| {
        seed_spawn_lane(COORD, &worker(i), &lanes[i]).unwrap();
    });
    wave(|i| {
        let mut todos = load_todos(&worker(i)).unwrap();
        assert_eq!(todos.len(), 2);
        todos[0].status = "completed".into();
        save_todos(&worker(i), &todos).unwrap();
    });

    // Simultaneous named coordinator edits must rebase rather than replacing
    // other changes with the snapshot taken before dependency validation.
    wave(|i| {
        let ctx = test_ctx(COORD, home.path());
        let input = json!({"update":[{"name": tasks(i)[1], "description": label(i)}]});
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(crate::tool::todo::TodoTool::new().execute(input, ctx))
            .unwrap();
    });
    let mut plan = load_todos(COORD).unwrap();
    assert_eq!(plan.len(), 2 * N);
    let mut ids = std::collections::HashSet::new();
    for (i, lane) in lanes.iter().enumerate().take(N) {
        for (j, name) in tasks(i).into_iter().enumerate() {
            let item = plan.iter_mut().find(|t| t.content == name).unwrap();
            assert!(ids.insert(item.id.clone()));
            assert_eq!(item.assigned_to.as_deref(), Some(worker(i).as_str()));
            assert_eq!(&crate::todo::stages::lane_id(item), lane);
            assert_eq!(item.status, if j == 0 { "completed" } else { "pending" });
            if j == 1 {
                assert_eq!(item.details.as_deref(), Some(label(i).as_str()));
                item.status = "in_progress".into();
            }
        }
    }
    save_todos(COORD, &plan).unwrap();
    for i in 0..N {
        let todos = load_todos(&worker(i)).unwrap();
        assert_eq!(todos.len(), 2);
        for (j, name) in tasks(i).into_iter().enumerate() {
            assert_eq!(todos[j].content, name);
            assert_eq!(
                todos[j].status,
                if j == 0 { "completed" } else { "in_progress" }
            );
        }
    }
}

#[test]
fn spawning_one_lane_only_refreshes_that_worker() {
    use crate::server::swarm_todo_link::seed_spawn_lane;
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let add = |label: &str, task: &str| {
        super::super::prepare_spawn_lane("root", label, Some(1), None, &[task.to_owned()])
            .unwrap()
            .0
    };
    let old = add("old", "work");
    seed_spawn_lane("root", "worker1", &old).unwrap();
    let path = home.path().join("todos/worker1.json");
    std::fs::remove_file(&path).unwrap();
    let new = add("new", "new task");
    seed_spawn_lane("root", "worker2", &new).unwrap();
    assert!(!path.exists(), "unrelated spawn reseeded an old worker");
    assert_eq!(add("old", "follow up"), old);
    assert_eq!(crate::todo::load_todos("worker1").unwrap().len(), 2);
    assert_eq!(crate::todo::load_todos("worker2").unwrap().len(), 1);
}

#[test]
fn spawn_does_not_replace_an_unreadable_plan() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("todos/root.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[").unwrap();
    assert!(super::super::prepare_spawn_lane("root", "one", None, None, &[]).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "[");

    // An unreadable ownership file is not an unlinked worker. Taking a
    // private lock in that case would bypass the swarm's serialization.
    let links = home.path().join("todos/worker-lane-links.json");
    std::fs::write(&links, "[").unwrap();
    assert!(super::super::prepare_spawn_lane("worker", "two", None, None, &[]).is_err());
    assert_eq!(std::fs::read_to_string(&links).unwrap(), "[");
    assert!(!home.path().join("todos/worker.json").exists());
    assert!(!home.path().join("todos/worker.lock").exists());
}
