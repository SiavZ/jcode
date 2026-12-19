// Purpose: Check captured swarm fields, plugin data preparation and literal argument expansion.
// Invariants: Untrusted payload fields cannot replace the captured identity. Discovery and nonmatching hooks leave data untouched.
// Outbound module/file tree:
// crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/hooks/plugin_hooks.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/plugin.rs
// ├── crates/jcode-base/src/plugin/activation.rs
// ├── crates/jcode-base/src/plugin/data.rs
// ├── crates/jcode-base/src/plugin_components_tests_fixture.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

use super::*;

#[test]
fn tool_payload_cannot_replace_captured_swarm_metadata() {
    let session = "plugin-payload-captured-identity";
    super::super::register_swarm_identity(
        session,
        super::super::SwarmIdentity {
            swarm_id: "trusted-swarm".into(),
            coordinator_session_id: "trusted-coordinator".into(),
            parent_session_id: "trusted-parent".into(),
            label: None,
            agent_type: None,
        },
    );
    let input = json!({"swarm_id":"forged-swarm", "parent_session_id":"forged-parent"});
    let mut event = HookEvent::new("post_tool")
        .session_id(session)
        .plugin_tool_payload(input.clone(), json!({"swarm_id":"forged-response"}));
    context::capture_event_context(&mut event);
    super::super::forget_swarm_identity(session);
    let value = payload(&event, Some(&input.to_string()));
    assert_eq!(value["swarm_id"], "trusted-swarm");
    assert_eq!(value["parent_session_id"], "trusted-parent");
    assert_eq!(value["tool_input"], input);
    assert_eq!(value["tool_response"]["swarm_id"], "forged-response");
}

#[tokio::test]
async fn plugin_data_discovery_is_inert_and_runtime_env_and_argv_are_qualified() {
    use crate::plugin::PluginScope;
    use crate::plugin_components::fixture::{Fixture, write};
    let f = Fixture::new();
    let installed = f
        .manager
        .install("registry-fixture", PluginScope::User)
        .unwrap();
    write(&installed.root.join("hooks/hooks.json"), &json!({"hooks":{"PreToolUse":[{
        "matcher":"^Bash$", "hooks":[
            {"type":"command", "command":"printf '%s' \"$CLAUDE_PLUGIN_DATA\""},
            {"type":"command", "command":"/bin/echo", "args":["${CLAUDE_PLUGIN_DATA}/a file; $(touch should-not-exist)"]}
        ]
    }]}}).to_string());
    let root = f.manager.enabled_roots().unwrap().remove(0);
    let data = crate::plugin::data_path(&root).unwrap();
    let event = HookEvent::new("pre_tool")
        .cwd(f.project.to_string_lossy())
        .field("TOOL_NAME", "bash");
    assert!(configured("pre_tool", f.project.to_str().unwrap()));
    let hooks = commands(&event);
    assert_eq!(hooks.len(), 2);
    assert!(!data.exists(), "listing must not prepare data");
    let unmatched = HookEvent::new("pre_tool")
        .cwd(f.project.to_string_lossy())
        .field("TOOL_NAME", "read");
    assert!(execute(&hooks[0], &unmatched, Some("{}")).await.is_none());
    assert!(!data.exists(), "a nonmatching hook must not prepare data");

    struct ParentData(Option<std::ffi::OsString>);
    impl Drop for ParentData {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => crate::env::set_var("CLAUDE_PLUGIN_DATA", value),
                None => crate::env::remove_var("CLAUDE_PLUGIN_DATA"),
            }
        }
    }
    let _parent = ParentData(jcode_env::var_os("CLAUDE_PLUGIN_DATA"));
    crate::env::set_var("CLAUDE_PLUGIN_DATA", "/wrong-parent-data");
    let output = execute(&hooks[0], &event, Some("{}")).await.unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        data.to_string_lossy()
    );
    assert!(data.is_dir());
    let output = execute(&hooks[1], &event, Some("{}")).await.unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{}/a file; $(touch should-not-exist)\n", data.display())
    );
    assert!(!f.project.join("should-not-exist").exists());
}

#[tokio::test]
async fn unsafe_plugin_data_directory_prevents_hook_spawn() {
    use crate::plugin::PluginScope;
    use crate::plugin_components::fixture::{Fixture, write};
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let installed = f
        .manager
        .install("registry-fixture", PluginScope::User)
        .unwrap();
    write(
        &installed.root.join("hooks/hooks.json"),
        &json!({"hooks":{"PreToolUse":[{"hooks":[{
            "type":"command", "command":"touch \"$CLAUDE_PLUGIN_ROOT/should-not-run\""
        }]}]}})
        .to_string(),
    );
    let root = f.manager.enabled_roots().unwrap().remove(0);
    let data = crate::plugin::data_path(&root).unwrap();
    std::fs::create_dir_all(data.parent().unwrap()).unwrap();
    symlink(&f.other, &data).unwrap();
    let (hooks, diagnostics) = load_plugin(&root);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let event = HookEvent::new("pre_tool").cwd(f.project.to_string_lossy());
    assert!(execute(&hooks[0], &event, Some("{}")).await.is_none());
    assert!(!root.root.join("should-not-run").exists());
    assert!(std::fs::read_dir(&f.other).unwrap().next().is_none());
}

#[test]
fn argv_plugin_paths_are_one_pass_and_do_not_expand_prefix_variables() {
    let root = Path::new("/code/${CLAUDE_PLUGIN_DATA}");
    let data = Path::new("/data/$CLAUDE_PLUGIN_ROOT");
    assert_eq!(
        expand_plugin_paths(
            "${CLAUDE_PLUGIN_ROOT}:$CLAUDE_PLUGIN_DATA:$CLAUDE_PLUGIN_DATA_EXTRA",
            root,
            Some(data)
        ),
        "/code/${CLAUDE_PLUGIN_DATA}:/data/$CLAUDE_PLUGIN_ROOT:$CLAUDE_PLUGIN_DATA_EXTRA"
    );
}
