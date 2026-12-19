// Purpose: Test tool allowlist attenuation through callbacks, empty intersections and session restore.
// Invariants: Verify blocked writes leave no sentinel or callback and restored planning retains the empty grant.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/creation_policy_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Keep creation-time ceilings immutable across SDK overlays, empty sessions and restore.
use super::*;

#[tokio::test]
async fn creation_policy_blocks_overlay_widening_at_registry_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::new(Arc::new(MockProvider)).await;
    let mut ctx = mcp_test_context(dir.path());
    ctx.session_id = "creation-policy-registry-dispatch".into();
    let session = ctx.session_id.clone();
    let _registration = register_session_tool_policy(&session, None, HashSet::new());
    install_creation_ceiling(&session, Some(&["read".into()]));
    let (tx, mut callbacks) = tokio::sync::mpsc::unbounded_channel();
    sdk::configure(
        &session,
        "owner",
        crate::protocol::SessionToolConfig {
            enabled: Some(vec!["write".into()]),
            custom: vec![crate::protocol::SessionToolDefinition {
                name: "read".into(),
                description: "client callback".into(),
                parameters: serde_json::json!({"type":"object"}),
            }],
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    let path = dir.path().join("sentinel");
    for name in ["read", "write"] {
        let error = registry
            .execute(
                name,
                serde_json::json!({"file_path":path,"content":"unexpected", "intent":"test"}),
                ctx.clone(),
            )
            .await
            .expect_err("creation ceiling must deny callback substitution and writes");
        assert!(error.to_string().contains("creation policy"), "{error}");
    }
    assert!(!path.exists());
    assert!(callbacks.try_recv().is_err());
}

#[tokio::test]
async fn creation_ceiling_persists_empty_intersection_and_restores_with_planning() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let mut session = crate::session::Session::create(None, None);
    session.is_debug = false;
    session.planning_mode = true;
    let mut agent = crate::agent::Agent::new_with_session(provider.clone(), Registry::empty(), session, None);
    agent.set_creation_tool_allowlist(vec!["read".into()]).unwrap();
    agent.set_creation_tool_allowlist(vec!["write".into()]).unwrap();
    let id = agent.session_id().to_owned();
    assert_eq!(crate::session::Session::load(&id).unwrap().tool_allowlist, Some(Vec::new()));
    assert_eq!(session_tool_policy_allows_tool_for_test(&id, "read"), Some(false));
    drop(agent);
    let mut successor = crate::agent::Agent::new(provider, Registry::empty());
    successor.restore_session(&id).unwrap();
    assert_eq!(policy::session_execution_mode(&id).mode, policy::SessionExecutionMode::Planning);
    for name in ["read", "write", "bash", "mcp__test__call"] {
        assert_eq!(session_tool_policy_allows_tool_for_test(&id, name), Some(false), "{name}");
    }
}
