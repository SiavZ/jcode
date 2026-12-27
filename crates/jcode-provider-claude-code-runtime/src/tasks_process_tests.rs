// Purpose: Exercise native task inspection and stopping through a child process and JSON router.
// Invariants: Stopping one agent must keep the parent and sibling agent available.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Purpose: Exercise native task controls through the real child process and JSON router.

use super::*;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

#[test]
fn native_task_process_controls_keep_the_parent_and_other_agent_running() {
    // The env lock is a std mutex: hold it here, outside the future, not across its awaits.
    let _env = jcode_base::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run_native_task_process_controls());
}

async fn run_native_task_process_controls() {
    let temp = tempfile::tempdir().unwrap();
    struct Env(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for Env {
        fn drop(&mut self) {
            for (key, value) in self.0.drain(..) {
                match value {
                    Some(value) => jcode_base::env::set_var(key, value),
                    None => jcode_base::env::remove_var(key),
                }
            }
        }
    }
    let _home = Env(["JCODE_HOME", "TMPDIR", "JCODE_TEST_SESSION"]
        .into_iter()
        .map(|key| {
            let old = jcode_env::var_os(key);
            jcode_base::env::set_var(
                key,
                if key == "JCODE_TEST_SESSION" {
                    std::ffi::OsStr::new("1")
                } else {
                    temp.path().as_os_str()
                },
            );
            (key, old)
        })
        .collect());
    let script = temp.path().join("fake-claude");
    std::fs::write(&script, r#"#!/usr/bin/env python3
import json,sys
def emit(value):
    print(json.dumps(value),flush=True)
for raw in sys.stdin:
    line=json.loads(raw)
    request=line.get('request',{})
    kind=request.get('subtype')
    response={}
    if kind=='task_probe':
        emit({'type':'system','subtype':'background_tasks_changed','tasks':[
            {'task_id':'agent-a','task_type':'local_agent','description':'Review diff','tool_use_id':'tool-a','run_id':'01'},
            {'task_id':'agent-b','task_type':'local_agent','description':'Run tests','tool_use_id':'tool-b','run_id':'01'}]})
        emit({'type':'assistant','parent_tool_use_id':'tool-a','message':{'content':[{'type':'text','text':'Child-only findings'}]}})
        emit({'type':'assistant','parent_tool_use_id':None,'message':{'content':[{'type':'text','text':'Parent still working'}]}})
    if kind=='stop_task':
        assert request['task_id']=='agent-a'
        emit({'type':'system','subtype':'task_notification','task_id':'agent-a','run_id':'01','status':'stopped','summary':'Stopped by user'})
    emit({'type':'control_response','response':{'subtype':'success','request_id':line['request_id'],'response':response}})
"#).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let child = spawn_script(temp.path(), &script).await;
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let (out, _events) = mpsc::channel(1);
    child.attach_turn(sender, &out);
    child
        .control(json!({"subtype":"task_probe"}), Duration::from_secs(3))
        .await
        .unwrap();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings::default());
    provider.state.lock().await.child = Some(child.clone());
    *provider.control_child.lock().unwrap() = Some(Arc::downgrade(&child));
    let _busy_state = provider.state.lock().await;
    let _busy_parent = provider.turn_lock.lock().await;
    let tasks = provider.native_tasks().await.unwrap();
    assert_eq!(tasks.len(), 2);
    assert!(
        tasks
            .iter()
            .find(|task| task.task_id == "agent-a")
            .unwrap()
            .output
            .contains("Child-only findings")
    );
    assert!(
        provider
            .stop_native_task("another-session-task", "01")
            .await
            .is_err()
    );
    assert!(
        provider
            .stop_native_task("agent-a", "stale-run")
            .await
            .is_err()
    );
    tokio::time::timeout(
        Duration::from_secs(3),
        provider.stop_native_task("agent-a", "01"),
    )
    .await
    .unwrap()
    .unwrap();
    let tasks = provider.native_tasks().await.unwrap();
    assert_eq!(
        tasks
            .iter()
            .find(|task| task.task_id == "agent-a")
            .unwrap()
            .status,
        "stopped"
    );
    assert!(
        tasks
            .iter()
            .find(|task| task.task_id == "agent-b")
            .unwrap()
            .is_running()
    );
    assert!(child.is_alive());
    let mut translator = translate::Translator::new("test login", None);
    let mut parent_text = String::new();
    while let Ok(event) = receiver.try_recv() {
        if let process::ChildEvent::Line(line) = event {
            for event in translator.handle(&line).events {
                if let jcode_message_types::StreamEvent::TextDelta(text) = event {
                    parent_text.push_str(&text);
                }
            }
        }
    }
    assert_eq!(parent_text, "Parent still working");
    child.shutdown().await;
}

async fn spawn_script(dir: &std::path::Path, script: &std::path::Path) -> Arc<ChildHandle> {
    std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o700)).unwrap();
    process::spawn(
        LaunchConfig {
            binary: script.display().to_string(),
            instance: ClaudeCodeInstance::default(),
            spec: SpawnSpec {
                model: "model".into(),
                effort: None,
                permission_mode: "default".into(),
                setting_sources: Vec::new(),
                session: SessionStart::New("native-task-test".into()),
                expose_mcp: false,
                host_file_tools: Vec::new(),
                launch_args: Vec::new(),
                session_context: Default::default(),
            },
            cwd: Some(dir.into()),
            append_system_prompt: String::new(),
            jcode_session: Arc::new(StdMutex::new(Some("task-process-test".into()))),
            wake_tokens: Default::default(),
        },
        &[],
    )
    .await
    .unwrap()
}

/// Another writer waits on a pipe the CLI no longer reads and holds stdin.
#[tokio::test]
async fn shutdown_does_not_wait_for_a_stuck_writer() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("fake-claude");
    std::fs::write(&script, r#"#!/usr/bin/env python3
import json,sys,time
line=json.loads(sys.stdin.readline())
print(json.dumps({'type':'control_response','response':{'subtype':'success','request_id':line['request_id'],'response':{}}}),flush=True)
time.sleep(300)
"#).unwrap();
    let child = spawn_script(temp.path(), &script).await;
    let writer = child.clone();
    let stuck = tokio::spawn(async move { writer.send(&json!("x".repeat(1_000_000))).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!stuck.is_finished(), "the pipe is full");
    let stopped = tokio::time::timeout(Duration::from_secs(15), child.shutdown()).await;
    assert!(stopped.is_ok(), "shutdown hangs on the stuck writer");
    let write = tokio::time::timeout(Duration::from_secs(5), stuck).await;
    assert!(write.unwrap().unwrap().is_err(), "the writer is let go");
}
