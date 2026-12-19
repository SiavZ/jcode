// Purpose: Exercise colliding MCP servers through connect, discovery, dispatch, failure reporting and disconnect.
// Invariants: The child runs the exact lifecycle test in a disposable home. Calls preserve original tool identities and denies survive alias changes.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/tests/mcp_collision_stdio.rs
// ├── crates/jcode-app-core/src/tool/batch.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/registry_lifecycle.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: python3 [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Stdio protocol fixture shared in spirit with jcode-base/tests/mcp_stdio_collision_integration.rs.
const SERVER: &str = r#"
import json, os, sys
server, names = sys.argv[1], json.loads(sys.argv[2])
for line in sys.stdin:
    req = json.loads(line)
    method = req.get('method')
    if method == 'shutdown':
        break
    if 'id' not in req:
        continue
    reply = {'jsonrpc': '2.0', 'id': req['id']}
    if method == 'initialize':
        result = {'protocolVersion': '2024-11-05', 'capabilities': {'tools': {}},
                  'serverInfo': {'name': server, 'version': '1'}}
    elif method == 'tools/list':
        result = {'tools': [{'name': name, 'description': server + ':' + name,
                            'inputSchema': {'type': 'object', 'properties': {
                                'token': {'type': 'string'}}}} for name in names]}
    elif method == 'tools/call' and req['params']['name'] in names:
        value = {'server': server, 'tool': req['params']['name'],
                 'arguments': req['params']['arguments'], 'pid': os.getpid()}
        failed = value['arguments'].get('token') == 'fail'
        text = 'fixture rejected input' if failed else json.dumps(value)
        result = {'content': [{'type': 'text', 'text': text}], 'isError': failed}
    else:
        reply['error'] = {'code': -32602, 'message': 'unknown method or original tool name'}
        print(json.dumps(reply), flush=True)
        continue
    reply['result'] = result
    print(json.dumps(reply), flush=True)
"#;

#[test]
fn mcp_collision_manual_lifecycle_real_stdio() {
    const MARKER: &str = "JCODE_MCP_MANAGEMENT_TEST_CHILD";
    if jcode_env::var_os(MARKER).is_none() {
        if !jcode_env::command("python3")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            eprintln!("SKIP: python3 unavailable for real MCP stdio test");
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let mut child = jcode_env::command(std::env::current_exe().unwrap());
        child.env_clear();
        for key in ["PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SYSTEMROOT"] {
            if let Some(value) = jcode_env::var_os(key) {
                child.env(key, value);
            }
        }
        for key in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
        ] {
            child.env(key, home.path());
        }
        let status = child
            .env(MARKER, "1")
            .env("JCODE_HOME", home.path().join("jcode"))
            .env("JCODE_RUNTIME_DIR", home.path().join("runtime"))
            .current_dir(home.path())
            .args([
                "--exact",
                "tool::tests::mcp_collision::mcp_collision_manual_lifecycle_real_stdio",
                "--nocapture",
            ])
            .status()
            .unwrap();
        assert!(
            status.success(),
            "isolated management test failed: {status}"
        );
        return;
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let registry = Registry::new(Arc::new(MockProvider)).await;
            let manager = Arc::new(RwLock::new(crate::mcp::McpManager::with_config(
                crate::mcp::McpConfig::default(),
            )));
            let management = mcp::McpManagementTool::new(Arc::clone(&manager)).with_registry(registry.clone());
            let ctx = mcp_test_context(std::path::Path::new("."));
            let catalog = collision_catalog();
            let aliases = crate::mcp::dispatch_names(&catalog);
            let legacy = crate::mcp::dispatch_name(&catalog[0].0, &catalog[0].1.name);
            for (index, (server, tool)) in catalog.iter().enumerate() {
                let output = management.execute(serde_json::json!({
                    "action":"connect", "server":server, "command":"python3",
                    "args":["-I", "-S", "-u", "-c", SERVER, server, serde_json::to_string(&vec![&tool.name]).unwrap()]
                }), ctx.clone()).await.unwrap();
                assert!(output.output.contains("Connected to MCP server"), "{}", output.output);
                if index == 1 { assert!(output.output.contains(&aliases[1]), "{}", output.output); }
            }
            assert!(!registry.tool_names().await.contains(&legacy));
            let listed = management.execute(serde_json::json!({"action":"list"}), ctx.clone()).await.unwrap();
            let discovered = management.execute(serde_json::json!({"action":"search"}), ctx.clone()).await.unwrap();
            let discovered: Value = serde_json::from_str(&discovered.output).unwrap();
            assert_eq!(discovered.as_array().unwrap().len(), 2);
            for (index, alias) in aliases.iter().enumerate() {
                assert!(listed.output.contains(alias));
                let output = registry.execute(alias, serde_json::json!({"token":"marker"}), ctx.clone()).await.unwrap();
                let value: Value = serde_json::from_str(&output.output).unwrap();
                assert_eq!(value["server"], catalog[index].0);
                assert_eq!(value["tool"], catalog[index].1.name);
                let unified = management.execute(serde_json::json!({
                    "action":"call", "server":catalog[index].0,
                    "tool":catalog[index].1.name, "arguments":{"token":"unified"}
                }), ctx.clone()).await.unwrap();
                let unified: Value = serde_json::from_str(&unified.output).unwrap();
                assert_eq!(unified["server"], catalog[index].0);
                assert_eq!(unified["tool"], catalog[index].1.name);
                assert_eq!(unified["arguments"]["token"], "unified");
            }
            let failed = serde_json::json!({"token":"fail"});
            let direct = registry.execute(&aliases[0], failed.clone(), ctx.clone()).await;
            let deferred = management.execute(serde_json::json!({
                "action":"call", "server":"server-a", "tool":"query-docs", "arguments":failed
            }), ctx.clone()).await;
            for result in [direct, deferred] {
                assert_eq!(result.as_ref().unwrap_err().to_string(), "fixture rejected input");
                let event = Registry::post_tool_event(
                    "post_tool", &aliases[0], &failed, &ctx, result.as_ref(), 1,
                );
                assert!(event.fields.contains(&("STATUS", "error".into())));
                assert!(event.fields.contains(&("ERROR", "fixture rejected input".into())));
            }
            let batch = batch::BatchTool::new(registry.downgrade()).execute(serde_json::json!({
                "tool_calls":[
                    {"tool":aliases[0],"parameters":failed},
                    {"tool":aliases[1],"parameters":{"token":"ok"}}
                ]
            }), ctx.clone()).await.unwrap();
            assert!(batch.output.contains("Error: fixture rejected input"), "{}", batch.output);
            assert!(batch.output.contains("Completed: 1 succeeded, 1 failed"), "{}", batch.output);
            set_session_tool_policy(&ctx.session_id, None, HashSet::from([aliases[0].clone()]));
            let deferred = mcp::McpCallTool::new(Arc::clone(&manager)).with_registry(registry.clone());
            let denied = deferred.execute(serde_json::json!({"server":"server-a","tool":"query-docs","arguments":{}}), ctx.clone()).await.unwrap_err();
            assert!(denied.to_string().contains("not allowed"));
            let peer = deferred.execute(serde_json::json!({"server":"server_a","tool":"query_docs","arguments":{}}), ctx.clone()).await.unwrap();
            assert_eq!(serde_json::from_str::<Value>(&peer.output).unwrap()["server"], "server_a");
            set_session_tool_policy(&ctx.session_id, None, HashSet::from([aliases[1].clone()]));
            management.execute(serde_json::json!({"action":"disconnect","server":"server-a"}), ctx.clone()).await.unwrap();
            let names = registry.tool_names().await;
            assert!(names.contains(&legacy));
            assert!(!names.contains(&aliases[0]));
            assert!(!names.contains(&aliases[1]));
            let denied = registry.execute(&legacy, serde_json::json!({}), ctx.clone()).await.unwrap_err();
            assert!(denied.to_string().contains("disabled"));
            let denied = deferred.execute(serde_json::json!({"server":"server_a","tool":"query_docs","arguments":{}}), ctx.clone()).await.unwrap_err();
            assert!(denied.to_string().contains("not allowed"));
            clear_session_tool_policy(&ctx.session_id);
            let peer = registry.execute(&legacy, serde_json::json!({}), ctx.clone()).await.unwrap();
            assert_eq!(serde_json::from_str::<Value>(&peer.output).unwrap()["server"], "server_a");
            management.execute(serde_json::json!({"action":"disconnect","server":"server_a"}), ctx).await.unwrap();
            assert!(!registry.tool_names().await.iter().any(|name| name.starts_with("mcp__")));
        }).await.expect("management lifecycle exceeded 30 seconds");
    });
}
