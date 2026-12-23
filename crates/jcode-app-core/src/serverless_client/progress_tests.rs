// Purpose: Replay gateway text, tools, reasoning, video and task cards through the live relay.
// Invariants: Bind task updates to the intended session and suppress duplicate final output.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/progress_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_todos.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn live_relay_mirrors_gateway_card_only_to_bound_session() {
    use crate::{serverless_todos, todo};
    use jcode_serverless::gateway::LiveTurnProgress;
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let remote = "tenant::session-a";
    let mut last = None;
    assert!(serverless_todos::snapshot(remote, &mut last).is_none());
    let item = todo::TodoItem {
        id: "1".into(),
        content: "Say hi".into(),
        status: "in_progress".into(),
        ..Default::default()
    };
    todo::save_todos(remote, std::slice::from_ref(&item)).unwrap();
    todo::save_plan(
        remote,
        &todo::TodoPlan {
            title: Some("Greetings".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let goal = todo::TodoGoal {
        feedback_loop: Some("Read worker reply".into()),
        ..Default::default()
    };
    todo::save_goals(remote, std::slice::from_ref(&goal)).unwrap();
    let event = serverless_todos::snapshot(remote, &mut last).unwrap();
    assert!(
        serverless_todos::apply("../bad", last.as_deref().unwrap(), &Default::default()).is_err()
    );
    assert!(serverless_todos::snapshot(remote, &mut last).is_none());
    let mut p = LiveTurnProgress::default();
    p.events
        .push(serde_json::from_value(serde_json::to_value(event).unwrap()).unwrap());
    let mut relay = LiveRelay::default();
    assert!(
        relay
            .progress(Progress::Snapshot(p.clone()), "session-a")
            .is_empty()
    );
    assert_eq!(todo::load_todos("session-a").unwrap(), [item]);
    assert_eq!(todo::load_goals("session-a").unwrap(), [goal]);
    assert_eq!(turn_plan_title("session-a").as_deref(), Some("Greetings"));
    assert!(todo::load_todos("session-b").unwrap().is_empty());
    todo::save_todos(remote, &[]).unwrap();
    p.events
        .push(serverless_todos::snapshot(remote, &mut last).unwrap());
    assert!(
        relay
            .progress(Progress::Snapshot(p.clone()), "session-a")
            .is_empty()
    );
    assert!(todo::load_todos("session-a").unwrap().is_empty());
}

#[test]
fn silent_video_preview_is_shown_once_without_changing_the_answer() {
    let mut relay = LiveRelay::default();
    let mut p = jcode_serverless::gateway::LiveTurnProgress {
        silent_video_preview: true,
        ..Default::default()
    };
    assert!(
        matches!(&relay.progress(Progress::Snapshot(p.clone()), "test")[..],
        [crate::message::StreamEvent::StatusDetail { detail }] if detail.contains("without audio"))
    );
    p.seq += 1;
    assert!(
        relay
            .progress(Progress::Snapshot(p.clone()), "test")
            .is_empty()
    );
    assert!(relay.progress(Progress::Handoff, "test").is_empty());
    assert!(
        relay
            .progress(Progress::Snapshot(p.clone()), "test")
            .is_empty()
    );
    assert!(!relay.shown_any);
    assert_eq!(relay.final_rest("answer".into()), "answer");
}

#[test]
fn live_relay_renders_remote_tools_and_reasoning_like_a_local_turn() {
    use crate::message::StreamEvent as S;
    use jcode_serverless::gateway::{LiveTurnEvent as L, LiveTurnProgress};
    let mut relay = LiveRelay::default();
    // An older-style text snapshot arrives before the first event.
    let mut p = LiveTurnProgress {
        text: "Let me ".into(),
        ..Default::default()
    };
    assert!(
        matches!(&relay.progress(Progress::Snapshot(p.clone()), "test")[..], [S::TextDelta(t)] if t == "Let me ")
    );
    p.text.push_str("look.");
    p.events = vec![
        L::Reasoning { text: "hmm".into() },
        L::ReasoningDone {
            duration_secs: Some(1.5),
        },
        L::Text {
            text: "Let me look.".into(),
        },
        L::ToolStart {
            id: "t1".into(),
            name: "read".into(),
        },
        L::ToolInput {
            id: Some("t1".into()),
            delta: "{\"path\":\"a\"}".into(),
        },
        L::ToolExec { id: "t1".into() },
        L::ToolDone {
            id: "t1".into(),
            output: "contents".into(),
            is_error: false,
        },
        L::Text {
            text: "Done".into(),
        },
    ];
    let out = relay.progress(Progress::Snapshot(p.clone()), "test");
    assert!(matches!(&out[0], S::ThinkingDelta(t) if t == "hmm"));
    assert!(matches!(&out[1], S::ThinkingDone { duration_secs } if *duration_secs == 1.5));
    // Only the not-yet-shown part of the text event is emitted.
    assert!(matches!(&out[2], S::TextDelta(t) if t == "look."));
    assert!(matches!(&out[3], S::ToolUseStart { id, name } if id == "t1" && name == "read"));
    assert!(matches!(&out[4], S::ToolInputDeltaFor { id, .. } if id == "t1"));
    assert!(matches!(&out[5], S::ToolUseEndFor { id } if id == "t1"));
    assert!(
        matches!(&out[6], S::ToolResult { tool_use_id, content, is_error: false } if tool_use_id == "t1" && content == "contents")
    );
    assert!(matches!(&out[7], S::TextDelta(t) if t == "Done"));
    assert_eq!(out.len(), 8);
    // Replayed snapshots are not re-rendered.
    assert!(
        relay
            .progress(Progress::Snapshot(p.clone()), "test")
            .is_empty()
    );
    // The final reply is the last assistant message: no duplicate append.
    assert_eq!(relay.final_rest("Done, all good".into()), ", all good");
}

#[test]
fn live_relay_final_rest_without_live_text_returns_whole_reply() {
    assert!(!LiveRelay::default().shown_any);
    assert_eq!(LiveRelay::default().final_rest("hi".into()), "hi");
}
