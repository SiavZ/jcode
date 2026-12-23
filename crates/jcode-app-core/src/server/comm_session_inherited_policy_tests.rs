// Purpose: Try a forbidden tool through definition, legacy and plain spawned workers.
// Invariants: Every worker must inherit the parent grant before invocation or publication.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Verify real definition, legacy and plain children inherit parent ceilings before invocation or publication.
#![allow(clippy::await_holding_lock)]
use super::*;

#[tokio::test]
async fn every_worker_kind_inherits_parent_grant_and_cannot_execute_a_forbidden_tool() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join(".git")).unwrap();
    let allowed = std::collections::HashSet::from(["read".into(), "bash".into(), "swarm".into()]);
    let denied = std::collections::HashSet::from(["edit".into()]);
    let parent = crate::tool::register_session_tool_policy_with_grant(
        "coord",
        Some(allowed),
        denied,
        Some(crate::tool::PolicyGrant::new(
            Some(std::collections::HashSet::from([
                "read".into(),
                "swarm".into(),
            ])),
            std::collections::HashSet::from(["bash".into()]),
        )),
    );
    let fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
    for (agent, text) in [
        (
            "policy-agent",
            "---\nname: policy-agent\ndescription: worker\ntools: [read, bash, edit]\n---\nReview only.\n",
        ),
        ("policy-agent", "Review only.\n"),
        ("", "unused"),
    ] {
        write_definition(home.root(), "agents", text);
        let id = fx.spawn(agent).await;
        let child = fx.sessions.read().await.get(&id).cloned().unwrap();
        let child = child.lock().await;
        let tools = child.tool_names().await;
        assert!(tools.contains(&"read".into()), "{tools:?}");
        assert!(
            !tools.contains(&"bash".into()) && !tools.contains(&"edit".into()),
            "{tools:?}"
        );
        let marker = project.path().join(format!("forbidden-{id}"));
        let ctx = crate::tool::ToolContext {
            session_id: id.clone(),
            message_id: "inheritance".into(),
            tool_call_id: "forbidden".into(),
            working_dir: Some(project.path().to_path_buf()),
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: crate::tool::ToolExecutionMode::Direct,
        };
        let readable = project.path().join("allowed.txt");
        std::fs::write(&readable, "allowed child read").unwrap();
        let read = child
            .registry()
            .execute(
                "read",
                serde_json::json!({"file_path": readable}),
                ctx.clone(),
            )
            .await
            .unwrap();
        assert!(
            read.output.contains("allowed child read"),
            "an inherited allowed tool must still work: {}",
            read.output
        );
        let result = child
            .registry()
            .execute(
                "bash",
                serde_json::json!({"command":format!("touch {}", marker.display())}),
                ctx,
            )
            .await;
        let error = result.expect_err("child invoked a tool outside its parent's immutable grant");
        assert!(
            error.to_string().contains("not allowed") || error.to_string().contains("is disabled"),
            "expected an authorization denial, not an unrelated tool error: {error:#}"
        );
        assert!(!marker.exists());
        let saved = crate::session::Session::load(&id)
            .unwrap()
            .tool_restriction
            .unwrap();
        assert!(saved.disallowed_tools.contains(&"bash".into()));
        assert!(saved.disallowed_tools.contains(&"edit".into()));
        crate::hooks::forget_swarm_identity(&id);
    }
    drop(parent);
    crate::tool::clear_session_tool_policy("coord");
}
