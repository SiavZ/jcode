// Purpose: Check background task, swarm worker and subagent notifications.
// Invariants: Events are built in memory.
// Outbound module/file tree:
// src/cli/acp/jcode_ext_tests/observer.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// └── src/cli/acp/jcode_ext_tests.rs
use super::*;

#[test]
fn background_task_progress_and_completion_are_structured() {
    use crate::bus::{
        BackgroundTaskCompleted, BackgroundTaskProgress, BackgroundTaskProgressEvent,
        BackgroundTaskProgressKind, BackgroundTaskProgressSource, BackgroundTaskStatus,
    };
    let ext = SessionExt::default();
    let progress =
        crate::message::format_background_task_progress_markdown(&BackgroundTaskProgressEvent {
            task_id: "bg2".into(),
            tool_name: "bash".into(),
            display_name: Some("cargo test".into()),
            session_id: "parent".into(),
            progress: BackgroundTaskProgress {
                kind: BackgroundTaskProgressKind::Determinate,
                percent: None,
                message: None,
                current: Some(3),
                total: Some(4),
                unit: Some("suites".into()),
                eta_seconds: None,
                updated_at: "now".into(),
                source: BackgroundTaskProgressSource::Reported,
            }
            .normalize(),
        });
    let notes = ext.observe("parent", &notification(progress));
    let params = &notes[0].2;
    assert_eq!(notes[0].1, "_jcode/background_task");
    assert_eq!(
        (
            &params["taskId"],
            &params["status"],
            &params["kind"],
            &params["label"]
        ),
        (
            &json!("bg2"),
            &json!("running"),
            &json!("command"),
            &json!("cargo test")
        )
    );
    assert_eq!(params["progress"]["percent"], 75.0);

    let done =
        crate::message::format_background_task_notification_markdown(&BackgroundTaskCompleted {
            task_id: "bg2".into(),
            tool_name: "bash".into(),
            display_name: Some("cargo test".into()),
            session_id: "parent".into(),
            status: BackgroundTaskStatus::Failed,
            exit_code: Some(101),
            output_preview: "error: 2 tests failed".into(),
            output_file: "/tmp/bg2.output".into(),
            duration_secs: 41.25,
            notify: true,
            wake: true,
        });
    let params = ext.observe("parent", &notification(done)).remove(0).2;
    assert_eq!(params["status"], "failed");
    assert_eq!(params["exitCode"], 101);
    assert_eq!(params["durationSecs"], 41.2);
    // Upstream's failure parser drops the `error:` severity prefix.
    assert_eq!(params["failureSummary"], "2 tests failed");
    assert_eq!(params["outputPreview"], "error: 2 tests failed");
    assert!(
        ext.observe("parent", &notification("plain peer message".into()))
            .is_empty()
    );
}

#[test]
fn swarm_workers_become_subagents_and_unchanged_refreshes_are_dropped() {
    let ext = SessionExt::default();
    let worker = |status: &str, detail: &str| {
        json!({"session_id":"child","friendly_name":"fox","status":status,"detail":detail,
            "task_label":"Fix parser tests","role":"agent","report_back_to_session_id":"parent",
            "status_age_secs":3,"runtime":{"model":"gpt-5","provider":"openai","elapsed_secs":9}})
    };
    let others = [
        json!({"session_id":"parent","status":"running"}),
        json!({"session_id":"stranger","status":"running","report_back_to_session_id":"other"}),
    ];
    let snapshot = |worker: Value| {
        let mut members = vec![worker];
        members.extend(others.iter().cloned());
        swarm(Value::Array(members))
    };
    let notes = ext.observe("parent", &snapshot(worker("running", "cargo test")));
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].2,
        json!({"sessionId":"parent","subagentId":"child","source":"swarm","childSessionId":"child",
            "title":"Fix parser tests","status":"running","rawStatus":"running","name":"fox",
            "progress":"cargo test","role":"agent","model":"gpt-5","provider":"openai"})
    );
    // Ages and elapsed time change every refresh; only lifecycle fields count.
    let mut aged = worker("running", "cargo test");
    aged["status_age_secs"] = json!(8);
    aged["runtime"]["elapsed_secs"] = json!(14);
    assert!(ext.observe("parent", &snapshot(aged)).is_empty());
    let done = ext.observe("parent", &snapshot(worker("completed", "all green")));
    assert_eq!(done[0].2["status"], "completed");
    assert_eq!(done[0].2["result"], "all green");
    assert!(done[0].2.get("progress").is_none());
    let crashed = ext.observe("parent", &snapshot(worker("crashed", "panic")));
    assert_eq!(crashed[0].2["status"], "failed");
}

#[test]
fn subagent_tool_calls_report_prompt_and_result() {
    let ext = SessionExt::default();
    let events = [
        ServerEvent::ToolStart {
            id: "t1".into(),
            name: "Task".into(),
        },
        ServerEvent::ToolStart {
            id: "t2".into(),
            name: "bash".into(),
        },
        ServerEvent::ToolInput {
            id: Some("t1".into()),
            delta: r#"{"description":"Explore auth","prompt":"find login","#.into(),
        },
        ServerEvent::ToolInput {
            id: Some("t1".into()),
            delta: r#""subagent_type":"Explore"}"#.into(),
        },
        ServerEvent::ToolExec {
            id: "t2".into(),
            name: "bash".into(),
        },
    ];
    for event in &events {
        assert!(ext.observe("parent", event).is_empty());
    }
    let started = ext.observe(
        "parent",
        &ServerEvent::ToolExec {
            id: "t1".into(),
            name: "Task".into(),
        },
    );
    assert_eq!(
        started[0].2,
        json!({"sessionId":"parent","subagentId":"t1","source":"tool","toolName":"Task",
            "parentToolCallId":"t1","title":"Explore auth","status":"running",
            "prompt":"find login","agentType":"Explore"})
    );
    let done = ext.observe(
        "parent",
        &ServerEvent::ToolDone {
            id: "t1".into(),
            name: "Task".into(),
            output: "login is in auth.rs".into(),
            error: None,
        },
    );
    assert_eq!(done[0].2["status"], "completed");
    assert_eq!(done[0].2["result"], "login is in auth.rs");
    let failed_bash = ServerEvent::ToolDone {
        id: "t2".into(),
        name: "bash".into(),
        output: String::new(),
        error: Some("exit 1".into()),
    };
    assert!(ext.observe("parent", &failed_bash).is_empty());
}

#[test]
fn running_background_tasks_are_tracked_until_they_end() {
    use crate::bus::{BackgroundTaskCompleted, BackgroundTaskStatus};
    let ext = SessionExt::default();
    let started = "**Background task started** `bg1` · `shell: sleep probe`";
    ext.observe("parent", &notification(started.into()));
    assert!(ext.reports_running_task());
    let done =
        crate::message::format_background_task_notification_markdown(&BackgroundTaskCompleted {
            task_id: "bg1".into(),
            tool_name: "bash".into(),
            display_name: None,
            session_id: "parent".into(),
            status: BackgroundTaskStatus::Completed,
            exit_code: Some(0),
            output_preview: String::new(),
            output_file: "/tmp/bg1.output".into(),
            duration_secs: 1.0,
            notify: true,
            wake: true,
        });
    ext.observe("parent", &notification(done));
    assert!(!ext.reports_running_task());
}
