// Purpose: Check the memory tool schema, Jev-only queried recall, scoped local operations and project memory persistence through the real manager.
// Invariants: Tests isolate JCODE_HOME and credential keys, queried recall without credentials fails closed without leaking content, and a test-mode tool never sees real project memory.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/memory/tests.rs
// ├── crates/jcode-app-core/src/tool/memory.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn schema_only_advertises_core_memory_fields() {
    let schema = MemoryTool::new().parameters_schema();
    let props = schema["properties"]
        .as_object()
        .expect("memory schema should have properties");

    assert!(props.contains_key("action"));
    assert!(props.contains_key("content"));
    assert!(props.contains_key("category"));
    assert!(props.contains_key("query"));
    assert!(props.contains_key("id"));
    assert!(props.contains_key("tags"));
    assert!(props.contains_key("scope"));
    assert!(props.contains_key("from_id"));
    assert!(props.contains_key("to_id"));
    assert!(props.contains_key("limit"));
    assert!(!props.contains_key("weight"));
    assert!(!props.contains_key("depth"));
    assert!(!props.contains_key("mode"));
}

fn test_ctx(working_dir: Option<std::path::PathBuf>) -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        message_id: "test-message".to_string(),
        tool_call_id: "test-tool-call".to_string(),
        working_dir,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

/// Sandbox disk credentials as well as environment keys. Restore even when
/// an assertion fails, so these public-interface tests never use real keys.
struct OfflineEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl OfflineEnv {
    fn new(home: &std::path::Path) -> Self {
        let keys = [
            "JCODE_HOME",
            "OPENROUTER_API_KEY",
            "JCODE_API_KEY",
            "TYPESAFE_API_KEY",
            "AIMLAPI_API_KEY",
            "JCODE_MEMORY_JEV_PROVIDER",
        ];
        let previous = keys
            .into_iter()
            .map(|key| (key, jcode_env::var_os(key)))
            .collect();
        crate::env::set_var("JCODE_HOME", home);
        for key in &keys[1..] {
            crate::env::remove_var(key);
        }
        Self(previous)
    }
}

impl Drop for OfflineEnv {
    fn drop(&mut self) {
        for (key, previous) in &self.0 {
            if let Some(value) = previous {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

#[tokio::test]
async fn queried_recall_uses_jev_for_default_and_legacy_aliases() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = OfflineEnv::new(home.path());
    let project = tempfile::tempdir().unwrap();
    let tool = MemoryTool::new();
    let ctx = || test_ctx(Some(project.path().to_path_buf()));
    tool.execute(
        json!({"action":"remember", "content":"jev-only-recall-probe", "scope":"project"}),
        ctx(),
    )
    .await
    .unwrap();

    for mode in [None, Some("jev"), Some("semantic"), Some("cascade")] {
        let mut input =
            json!({"action":"recall", "query":"jev-only-recall-probe", "scope":"project"});
        if let Some(mode) = mode {
            input["mode"] = json!(mode);
        }
        let error = tool
            .execute(input.clone(), ctx())
            .await
            .expect_err("populated query recall without credentials must fail closed");
        assert!(error.to_string().contains("Jev"), "{mode:?}: {error}");
        assert!(!error.to_string().contains("jev-only-recall-probe"));

        input["limit"] = json!(0);
        let output = tool
            .execute(input, ctx())
            .await
            .expect("zero limit must not require a key or a network request");
        assert!(!output.output.contains("id:"), "{}", output.output);
    }

    // An empty selected scope is not allowed to borrow candidates from
    // another scope (which would also require unavailable Jev credentials).
    let empty = tool
        .execute(
            json!({"action":"recall", "query":"probe", "scope":"global"}),
            ctx(),
        )
        .await
        .unwrap();
    assert!(empty.output.starts_with("No memories found"));
    let other_project = tempfile::tempdir().unwrap();
    let empty = tool
        .execute(
            json!({"action":"recall", "query":"probe", "scope":"project"}),
            test_ctx(Some(other_project.path().to_path_buf())),
        )
        .await
        .unwrap();
    assert!(empty.output.starts_with("No memories found"));
}

#[tokio::test]
async fn local_memory_operations_honor_scope_and_limits_without_credentials() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = OfflineEnv::new(home.path());
    let project = tempfile::tempdir().unwrap();
    let tool = MemoryTool::new();
    let ctx = || test_ctx(Some(project.path().to_path_buf()));
    let mut remembered_id = None;
    for (scope, content) in [
        ("project", "local-probe project alpha"),
        ("project", "local-probe project beta"),
        ("global", "local-probe global gamma"),
    ] {
        let output = tool
            .execute(
                json!({"action":"remember", "content":content, "scope":scope}),
                ctx(),
            )
            .await
            .unwrap();
        assert!(output.output.contains(content));
        if scope == "global" {
            remembered_id = output
                .output
                .rsplit_once("[id: ")
                .map(|(_, tail)| tail.trim_end_matches(']').to_string());
        }
    }

    for action in ["list", "search"] {
        for (scope, expected) in [("project", 2), ("global", 1), ("all", 3)] {
            for limit in [None, Some(0), Some(1), Some(10)] {
                let mut input = json!({"action":action, "query":"local-probe", "scope":scope});
                if let Some(limit) = limit {
                    input["limit"] = json!(limit);
                }
                let output = tool.execute(input, ctx()).await.unwrap().output;
                assert_eq!(
                    output.matches("\n  id: ").count(),
                    limit.unwrap_or(expected).min(expected),
                    "{action} {scope} {limit:?}: {output}"
                );
                if scope == "project" {
                    assert!(!output.contains("global gamma"));
                } else if scope == "global" {
                    assert!(!output.contains("project alpha") && !output.contains("project beta"));
                }
            }
        }
    }

    for mode in [None, Some("recent")] {
        let mut input = json!({"action":"recall", "scope":"project", "limit":1});
        if let Some(mode) = mode {
            input["mode"] = json!(mode);
        }
        let output = tool.execute(input.clone(), ctx()).await.unwrap().output;
        assert_eq!(output.matches("local-probe").count(), 1);
        assert!(!output.contains("global gamma"));
        input["limit"] = json!(0);
        let output = tool.execute(input, ctx()).await.unwrap().output;
        assert!(!output.contains("local-probe"));
    }

    let forgotten = tool
        .execute(
            json!({"action":"forget", "id":remembered_id.expect("remember returned an ID")}),
            ctx(),
        )
        .await
        .unwrap();
    assert!(forgotten.output.starts_with("Forgot:"));
    let remaining = tool
        .execute(json!({"action":"list", "scope":"all"}), ctx())
        .await
        .unwrap();
    assert_eq!(remaining.output.matches("\n  id: ").count(), 2);
    assert!(!remaining.output.contains("global gamma"));
}

/// Issue #491 regression: project-scoped remember followed by list must
/// round-trip through the real (non-test-mode) manager when the tool
/// context carries a working dir.
#[tokio::test]
async fn project_scope_round_trips_with_working_dir() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().expect("home");
    let project = tempfile::tempdir().expect("project");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());

    let tool = MemoryTool::new();
    let remember = tool
        .execute(
            json!({
                "action": "remember",
                "content": "issue-491-probe",
                "scope": "project"
            }),
            test_ctx(Some(project.path().to_path_buf())),
        )
        .await
        .expect("remember should succeed");
    assert!(remember.output.contains("issue-491-probe"));

    let list = tool
        .execute(
            json!({ "action": "list", "scope": "project" }),
            test_ctx(Some(project.path().to_path_buf())),
        )
        .await
        .expect("list should succeed");
    assert!(
        list.output.contains("issue-491-probe"),
        "project-scoped memory must persist and be listed, got: {}",
        list.output
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

/// Issue #729 regression, behavioral rather than structural.
///
/// `create_headless_session` used to call `enable_memory_test_mode()`
/// unconditionally, so real swarm-spawned workers got throwaway storage and
/// could never read what the session that spawned them remembered. The fix
/// makes isolation an explicit per-caller choice, but the property that
/// actually matters to a user is this: with the same working directory, a
/// default registry's memory tool sees what was written, and a test-mode
/// one does not.
///
/// Driving `Tool::execute` (rather than inspecting a flag) means this stays
/// honest even if the internals are refactored.
#[tokio::test]
async fn swarm_worker_memory_sees_the_spawning_session_only_without_isolation() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().expect("home");
    let project = tempfile::tempdir().expect("project");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());

    // The session that spawns a worker records something project-scoped.
    let spawner = MemoryTool::new();
    spawner
        .execute(
            json!({
                "action": "remember",
                "content": "issue-729-spawner-note",
                "scope": "project"
            }),
            test_ctx(Some(project.path().to_path_buf())),
        )
        .await
        .expect("spawner remember should succeed");

    // A worker that kept real memory (the fixed path) must see it.
    let worker = MemoryTool::new();
    let seen = worker
        .execute(
            json!({ "action": "list", "scope": "project" }),
            test_ctx(Some(project.path().to_path_buf())),
        )
        .await
        .expect("worker list should succeed");
    assert!(
        seen.output.contains("issue-729-spawner-note"),
        "a swarm worker must see the spawning session's project memory, got: {}",
        seen.output
    );

    // A worker forced into test mode (the pre-fix path) cannot, no matter
    // that it has the identical working directory. This is the defect.
    let isolated = MemoryTool::new_test();
    let blind = isolated
        .execute(
            json!({ "action": "list", "scope": "project" }),
            test_ctx(Some(project.path().to_path_buf())),
        )
        .await
        .expect("isolated list should succeed");
    assert!(
        !blind.output.contains("issue-729-spawner-note"),
        "test mode unexpectedly saw real project memory, so this test cannot \
         distinguish the two paths: {}",
        blind.output
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
