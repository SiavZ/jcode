// Purpose: Exercise model discovery, cancellation, permissions and mixed media through a synthetic ACP agent.
// Invariants: Keep the executable outside user state and assert that prompts carry only the latest user task.
// Outbound module/file tree:
// crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-antigravity-runtime/src/rpc.rs
// ├── crates/jcode-provider-antigravity-runtime/src/transport.rs
// ├── crates/jcode-provider-antigravity/src/catalog.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: cp [test]
// ├── external: python3 [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio-stream [test]
// Inbound consuming file tree:
// crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// └── crates/jcode-provider-antigravity-runtime/src/session_restore_tests.rs
use super::*;
use tokio_stream::StreamExt;

#[test]
fn discovers_future_models_in_both_protocol_shapes() {
    for value in [
        json!({"models":{"currentModelId":"future-2099","availableModels":[{"modelId":"future-2099","name":"Future"}]}}),
        json!({"configOptions":[{"id":"agent-model","category":"model","currentValue":"future-2099","options":[{"group":"Future","options":[{"value":"future-2099","name":"Future"}]}]}]}),
    ] {
        let (snapshot, _) = transport::catalog(&value).unwrap();
        assert_eq!(snapshot.models[0].id, "future-2099");
        let provider = AntigravityProvider::new();
        provider.remember(snapshot);
        assert!(
            provider
                .available_models_for_switching()
                .contains(&"future-2099".into())
        );
        assert!(
            provider
                .model_routes()
                .iter()
                .any(|r| r.model == "future-2099" && r.api_method == "acp")
        );
    }
}
#[test]
fn malformed_catalog_cannot_replace_last_good() {
    let provider = AntigravityProvider::new();
    let (good, _) =
        transport::catalog(&json!({"models":{"availableModels":[{"modelId":"future-2099"}]}}))
            .unwrap();
    provider.remember(good.clone());
    assert!(transport::catalog(&json!({"models":{"availableModels":[{}]}})).is_err());
    provider.remember(CatalogSnapshot::default());
    assert_eq!(provider.snapshot(), good);
}
#[tokio::test]
async fn cached_prefetch_does_not_launch_agent_and_fork_is_isolated() {
    let provider = AntigravityProvider::new();
    let (good, _) =
        transport::catalog(&json!({"models":{"availableModels":[{"modelId":"future-2099"}]}}))
            .unwrap();
    provider.remember(good);
    provider.prefetch_models().await.unwrap();
    let fork = provider.fork();
    fork.set_model("antigravity:future-2099").unwrap();
    assert_ne!(provider.model(), fork.model());
    assert!(provider.agent.lock().await.is_none());
    assert!(provider.handles_tools_internally());
}
#[tokio::test]
async fn complete_rejects_empty_history_without_launching_agent() {
    let provider = AntigravityProvider::new();
    assert!(
        provider
            .complete(&[], &[], "never send", None)
            .await
            .is_err()
    );
}

/// Creates an executable test script without this process ever holding a
/// write handle to it. Another test thread can fork while such a handle is
/// open; the child keeps it until exec, and exec of the script then fails
/// with ETXTBSY even after the write finished or was renamed into place.
#[cfg(unix)]
pub(crate) fn publish_test_executable(path: &std::path::Path, source: &str) {
    use std::os::unix::fs::PermissionsExt;
    let source_path = path.with_extension("source");
    std::fs::write(&source_path, source).unwrap();
    // `cp` holds the only write handle to `path`, in its own process.
    let status = jcode_env::command("cp")
        .arg(&source_path)
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "cp failed: {status}");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
pub(crate) fn synthetic_agent(config: bool) -> (tempfile::TempDir, AntigravityProvider) {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("agy-synthetic");
    publish_test_executable(
        &script,
        r##"#!/usr/bin/env python3
import json, os, pathlib, sys, time
root = pathlib.Path(__file__).parent
with (root/'launches').open('a') as f: f.write(str(os.getpid())+'\n')
def send(v): print(json.dumps(v), flush=True)
for line in sys.stdin:
    req = json.loads(line)
    with (root/'requests').open('a') as f: f.write(json.dumps(req)+'\n')
    method, p = req['method'], req['params']
    result = {}
    if method == 'initialize':
        assert p['clientCapabilities'] == {}
        result = {'protocolVersion':1, 'agentCapabilities': {'promptCapabilities': {'image': (root/'images').exists()}}}
    elif method == 'session/new':
        assert p['mcpServers'] == []
        model = (root/'model').read_text()
        result = {'sessionId':str(os.getpid())}
        if (root/'broken').exists():
            result['models'] = {'availableModels':[{}]}
        elif (root/'config').exists():
            result['configOptions'] = [{'id':'agent-model','category':'model','type':'select','currentValue':model,'options':[{'value':model,'name':'Future'}]}]
        else:
            result['models'] = {'currentModelId':model,'availableModels':[{'modelId':model,'name':'Future'}]}
    elif method == 'session/prompt':
        if (root/'images').exists():
            assert p['prompt'] == [{'type':'image','mimeType':'image/png','data':'c3ludGhldGlj'}, {'type':'text','text':'inspect'}]
            text = 'image accepted'
        else:
            assert len(p['prompt']) == 1 and p['prompt'][0]['type'] == 'text'
            text = p['prompt'][0]['text']
        send({'jsonrpc':'2.0','method':'session/update','params':{'sessionId':p['sessionId'],'update':{'sessionUpdate':'agent_message_chunk','content':{'type':'text','text':text}}}})
        if text == 'stall':
            while True: time.sleep(60)
        result = {'stopReason':'end_turn'}
    elif method in ('session/set_config_option', 'session/set_model') and (root/'model-limited').exists():
        send({'jsonrpc':'2.0','id':req['id'],'error':{'code':-32000,'message':'usage limit reached, try again in 10 minutes'}})
        continue
    elif method in ('session/set_config_option', 'session/set_model') and (root/'model-crash').exists():
        sys.exit(1)
    elif method == 'session/set_config_option':
        assert p['configId'] == 'agent-model'
    elif method != 'session/set_model':
        raise AssertionError(method)
    send({'jsonrpc':'2.0','id':req['id'],'result':result})
"##,
    );
    std::fs::write(dir.path().join("model"), "future-2099").unwrap();
    if config {
        std::fs::write(dir.path().join("config"), "").unwrap();
    }
    let mut provider = AntigravityProvider::new();
    provider.set_model("default").unwrap();
    provider.test_command = Some(script);
    provider.set_working_dir(dir.path());
    provider.set_session_id("app-session-one");
    (dir, provider)
}

#[cfg(unix)]
#[tokio::test]
async fn subprocess_preserves_session_ignores_jcode_inputs_and_switches_models() {
    for config in [false, true] {
        let (dir, provider) = synthetic_agent(config);
        for task in ["first", "second", "third"] {
            let messages = [
                Message::user("old history must not be replayed"),
                Message::user(task),
            ];
            let mut stream = provider
                .complete_split(
                    &messages,
                    &[],
                    "secret static",
                    "secret dynamic",
                    Some("not-acp-session"),
                )
                .await
                .unwrap();
            assert!(
                matches!(stream.next().await.unwrap().unwrap(), StreamEvent::TextDelta(s) if s == task)
            );
            assert!(matches!(
                stream.next().await.unwrap().unwrap(),
                StreamEvent::MessageEnd { .. }
            ));
            assert!(stream.next().await.is_none());
            provider
                .set_model(if task == "first" {
                    "future-2099-choice"
                } else {
                    "default"
                })
                .unwrap();
        }
        let log = std::fs::read_to_string(dir.path().join("requests")).unwrap();
        assert!(!log.contains("secret"));
        assert!(!log.contains("old history"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("launches"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert!(log.contains(if config {
            "session/set_config_option"
        } else {
            "session/set_model"
        }));
        let fork = provider.fork();
        fork.set_session_id("fork-app-session");
        let mut stream = fork
            .complete(&[Message::user("fork")], &[], "", None)
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("launches"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn forced_refresh_bypasses_fresh_cache_and_failure_keeps_last_good() {
    let (dir, provider) = synthetic_agent(true);
    provider.prefetch_models().await.unwrap();
    std::fs::write(dir.path().join("model"), "future-2100").unwrap();
    provider.prefetch_models().await.unwrap();
    assert!(
        !provider
            .available_models_display()
            .contains(&"future-2100".into())
    );
    provider.refresh_model_catalog().await.unwrap();
    assert!(
        provider
            .available_models_for_switching()
            .contains(&"future-2100".into())
    );
    assert!(
        provider
            .model_routes()
            .iter()
            .any(|r| r.model == "future-2100")
    );
    let good = provider.snapshot();
    std::fs::write(dir.path().join("broken"), "").unwrap();
    assert!(provider.refresh_model_catalog().await.is_err());
    assert_eq!(provider.snapshot(), good);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn dropping_stream_kills_stalled_process_and_releases_session_mutex() {
    let (dir, provider) = synthetic_agent(false);
    let mut stream = provider
        .complete(&[Message::user("stall")], &[], "", None)
        .await
        .unwrap();
    assert!(matches!(
        stream.next().await.unwrap().unwrap(),
        StreamEvent::TextDelta(_)
    ));
    let pid = std::fs::read_to_string(dir.path().join("launches")).unwrap();
    let proc = std::path::PathBuf::from(format!("/proc/{}", pid.trim()));
    drop(stream);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !proc.exists() && provider.agent.lock().await.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("stream drop must kill/reap ACP and release worker");
    assert!(
        provider
            .complete(&[Message::user("must not silently restart")], &[], "", None)
            .await
            .is_err()
    );
    provider.set_session_id("new-app-session-after-cancel");
    let mut stream = provider
        .complete(&[Message::user("restarted")], &[], "", None)
        .await
        .unwrap();
    while let Some(event) = stream.next().await {
        event.unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("launches"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[tokio::test]
async fn native_permission_denial_is_visible_without_jcode_tool_events() {
    let bytes = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":\"permission\",\"method\":\"session/request_permission\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n"
    );
    let mut output = Vec::new();
    let mut rpc = rpc::Rpc::new(bytes.as_bytes(), &mut output);
    let (tx, mut rx) = mpsc::channel(8);
    rpc.request("session/prompt", json!({}), Some("own"), Some(&tx))
        .await
        .unwrap();
    assert!(
        matches!(rx.recv().await.unwrap().unwrap(), StreamEvent::StatusDetail { detail } if detail.contains("permission request declined"))
    );
    drop(rpc);
    assert!(String::from_utf8(output).unwrap().contains("cancelled"));
    assert!(rx.try_recv().is_err());
}

#[test]
fn native_agent_preserves_text_and_image_blocks_in_order() {
    let provider = AntigravityProvider::new();
    assert!(provider.owns_agent_loop());
    assert!(provider.supports_image_input());
    let with_image =
        Message::user_with_images("task", vec![("image/png".into(), "c3ludGhldGlj".into())]);
    assert_eq!(
        latest_task(&[with_image]).unwrap(),
        vec![
            json!({"type":"image","mimeType":"image/png","data":"c3ludGhldGlj"}),
            json!({"type":"text","text":"task"}),
        ]
    );
}

#[test]
fn native_image_capability_is_required_and_image_only_prompts_work() {
    let message = Message::user_with_images("", vec![("image/jpeg".into(), "aW1hZ2U=".into())]);
    let prompt = latest_task(&[message]).unwrap();
    assert_eq!(prompt.len(), 1);
    assert!(transport::validate_prompt_capabilities(&prompt, true).is_ok());
    assert!(
        transport::validate_prompt_capabilities(&prompt, false)
            .unwrap_err()
            .to_string()
            .contains("did not advertise")
    );
    assert!(
        transport::validate_prompt_capabilities(&[json!({"type":"text","text":"task"})], false)
            .is_ok()
    );
    let bad = Message::user_with_images("", vec![("text/plain".into(), "data".into())]);
    assert!(latest_task(&[bad]).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn image_prompt_uses_official_acp_blocks_and_declines_unsupported_runtime() {
    for supported in [false, true] {
        let (dir, provider) = synthetic_agent(false);
        if supported {
            std::fs::write(dir.path().join("images"), "").unwrap();
        }
        let input =
            Message::user_with_images("inspect", vec![("image/png".into(), "c3ludGhldGlj".into())]);
        let mut text = String::new();
        let mut error = None;
        let mut stream = match provider.complete(&[input], &[], "", None).await {
            Ok(stream) => stream,
            Err(refused) => {
                error = Some(refused.to_string());
                Box::pin(tokio_stream::empty())
            }
        };
        while let Some(event) = stream.next().await {
            match event {
                Ok(StreamEvent::TextDelta(chunk)) => text.push_str(&chunk),
                Err(e) => error = Some(e.to_string()),
                _ => {}
            }
        }
        if supported {
            assert!(error.is_none(), "{error:?}");
            assert_eq!(text, "image accepted");
        } else {
            assert!(error.unwrap().contains("did not advertise"));
            let requests = std::fs::read_to_string(dir.path().join("requests")).unwrap();
            assert!(!requests.contains("session/prompt"));
            // An unsupported image must not poison a healthy conversation.
            let mut followup = provider
                .complete(&[Message::user("text followup")], &[], "", None)
                .await
                .unwrap();
            let mut answer = String::new();
            while let Some(event) = followup.next().await {
                if let StreamEvent::TextDelta(chunk) = event.unwrap() {
                    answer.push_str(&chunk);
                }
            }
            assert_eq!(answer, "text followup");
        }
    }
}

#[tokio::test]
async fn native_image_payload_larger_than_old_text_limit_is_sent_without_loss() {
    let data = "A".repeat(2 * 1024 * 1024);
    let message = Message::user_with_images("inspect", vec![("image/png".into(), data.clone())]);
    let prompt = latest_task(&[message]).unwrap();
    let reply = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n";
    let mut output = Vec::new();
    let mut rpc = rpc::Rpc::new(&reply[..], &mut output);
    rpc.request(
        "session/prompt",
        json!({"sessionId":"synthetic-image","prompt":prompt}),
        None,
        None,
    )
    .await
    .unwrap();
    drop(rpc);
    let sent: Value = serde_json::from_slice(&output).unwrap();
    assert!(
        sent["params"]["prompt"][0]["data"]
            .as_str()
            .is_some_and(|sent| sent == data)
    );
    assert_eq!(sent["params"]["prompt"][0]["mimeType"], "image/png");
}

#[cfg(unix)]
#[tokio::test]
async fn application_session_and_working_directory_bindings_are_isolated() {
    let (dir, provider) = synthetic_agent(false);
    async fn finish(provider: &AntigravityProvider, task: &str) {
        let mut stream = provider
            .complete(&[Message::user(task)], &[], "", None)
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
    }
    finish(&provider, "one").await;
    provider.set_session_id("app-session-two");
    finish(&provider, "two").await;
    provider.set_session_id("app-session-one");
    assert!(
        provider
            .complete(&[Message::user("old context")], &[], "", None)
            .await
            .is_err()
    );
    provider.set_session_id("app-session-three");
    let cwd = dir.path().join("different-cwd");
    std::fs::create_dir(&cwd).unwrap();
    provider.set_working_dir(&cwd);
    finish(&provider, "three").await;
    let log = std::fs::read_to_string(dir.path().join("requests")).unwrap();
    let sessions: Vec<Value> = log
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .filter(|v: &Value| v["method"] == "session/new")
        .collect();
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0]["params"]["cwd"], dir.path().to_str().unwrap());
    assert_eq!(sessions[2]["params"]["cwd"], cwd.to_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("launches"))
            .unwrap()
            .lines()
            .count(),
        3
    );
}
