// Purpose: Exercise project and global graph filtering and numeric threshold boundaries.
// Invariants: Propagate storage errors, exclude inactive entries and compare the original score before rounding.
// Outbound module/file tree:
// crates/jcode-base/src/memory_jev/selection_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/graph_store.rs
// ├── crates/jcode-base/src/memory_graph.rs
// ├── crates/jcode-base/src/memory_jev.rs
// ├── crates/jcode-base/src/memory_jev_tests.rs
// ├── crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async-trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::memory_graph::MemoryGraph;

#[test]
fn manager_scope_active_filter_and_storage_failures() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let old = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let result = std::panic::catch_unwind(|| {
        let manager = MemoryManager::new_test().with_skills(false);
        let mut project = MemoryGraph::new();
        project.add_memory(entry("project", "project memory without embedding"));
        let mut inactive = entry("inactive", "superseded memory");
        inactive.active = false;
        project.add_memory(inactive);
        let mut global = MemoryGraph::new();
        global.add_memory(entry("global", "global memory without embedding"));
        manager.save_project_graph(&project).unwrap();
        manager.save_global_graph(&global).unwrap();
        assert_eq!(
            collect_scoped(&manager, MemoryScope::Project)
                .unwrap()
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["project"]
        );
        assert_eq!(
            collect_scoped(&manager, MemoryScope::Global)
                .unwrap()
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["global"]
        );
        assert_eq!(collect_scoped(&manager, MemoryScope::All).unwrap().len(), 2);
        std::fs::write(home.path().join("memory/test/test_global.json"), "not json").unwrap();
        assert!(collect_scoped(&manager, MemoryScope::Global).is_err());
        assert!(collect_scoped(&manager, MemoryScope::All).is_err());
        assert!(collect_scoped(&manager, MemoryScope::Project).is_ok());
    });
    match old {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

struct NumericScores;

#[async_trait]
impl RelevanceTransport for NumericScores {
    async fn evaluate(&self, state: Value, questions: Map<String, Value>) -> Result<Value> {
        let answers: Map<String, Value> = questions
            .keys()
            .map(|key| {
                let score: f64 = state["candidates"][key]["content"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                (key.clone(), json!({"type":"noul", "noul":score}))
            })
            .collect();
        Ok(json!({"answers":answers}))
    }
}

#[tokio::test]
async fn threshold_is_applied_before_rounding_and_results_sort_by_score() {
    let entries = vec![
        entry("a_low", "0.799999999"),
        entry("b_threshold", "0.8"),
        entry("c_high", "0.99"),
        entry("d_mid", "0.9"),
    ];
    let result = select_with_transport(&NumericScores, "q", entries.clone(), 10, 0.8)
        .await
        .unwrap();
    assert_eq!(
        result
            .iter()
            .map(|(e, _)| e.id.as_str())
            .collect::<Vec<_>>(),
        ["c_high", "d_mid", "b_threshold"]
    );
    let result = select_with_transport(&NumericScores, "q", entries, 1, 0.95)
        .await
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].0.id, "c_high");
}

#[tokio::test]
async fn only_oversize_or_inactive_entries_do_not_send_requests() {
    let mock = Mock::default();
    let mut inactive = entry("inactive", "relevant");
    inactive.active = false;
    let result = select_with_transport(
        &mock,
        "q",
        vec![entry("oversize", &"é".repeat(MAX_REQUEST_BYTES)), inactive],
        10,
        0.8,
    )
    .await
    .unwrap();
    assert!(result.is_empty());
    assert!(mock.calls.lock().unwrap().is_empty());
}
