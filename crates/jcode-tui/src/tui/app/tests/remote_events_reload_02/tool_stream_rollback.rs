// Purpose: Track interleaved tool inputs and native search rows through completion and retry.
// Invariants: Preserve sibling inputs and discard search rows only from the aborted attempt.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/tool_stream_rollback.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_tool_done_preserves_sibling_streaming_tool_inputs_and_intents() {
    // When one assistant message emits multiple tool calls, ToolDone for the
    // first call must not wipe the parsed input/intent of siblings that are
    // still waiting for their own results. A full clear made the second
    // webfetch/websearch row render with no intent or URL/query summary.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // First tool call streams in and finishes parsing its input.
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "tool_a".to_string(),
            name: "webfetch".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolInput {
            id: None,
            delta: r#"{"url":"https://example.com/a","intent":"Fetch page A"}"#.to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolExec {
            id: "tool_a".to_string(),
            name: "webfetch".to_string(),
        },
        &mut remote,
    );

    // Second tool call from the same assistant message also finishes parsing.
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "tool_b".to_string(),
            name: "webfetch".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolInput {
            id: None,
            delta: r#"{"url":"https://example.com/b","intent":"Fetch page B"}"#.to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolExec {
            id: "tool_b".to_string(),
            name: "webfetch".to_string(),
        },
        &mut remote,
    );

    // First result arrives. This must not erase tool_b's streamed input.
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolDone {
            id: "tool_a".to_string(),
            name: "webfetch".to_string(),
            output: "page A body".to_string(),
            error: None,
        },
        &mut remote,
    );

    let remaining = app.streaming_tool_calls();
    assert_eq!(remaining.len(), 1, "sibling tool call should survive");
    assert_eq!(remaining[0].id, "tool_b");
    assert_eq!(remaining[0].intent.as_deref(), Some("Fetch page B"));
    assert_eq!(
        remaining[0].input.get("url").and_then(|v| v.as_str()),
        Some("https://example.com/b")
    );

    // Second result arrives and its display message keeps the intent/url.
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolDone {
            id: "tool_b".to_string(),
            name: "webfetch".to_string(),
            output: "page B body".to_string(),
            error: None,
        },
        &mut remote,
    );
    assert!(app.streaming_tool_calls().is_empty());

    let tool_b_msg = app
        .display_messages()
        .iter()
        .rev()
        .find(|dm| dm.tool_data.as_ref().is_some_and(|td| td.id == "tool_b"))
        .expect("missing tool_b display message");
    let tool_b = tool_b_msg.tool_data.as_ref().unwrap();
    assert_eq!(tool_b.intent.as_deref(), Some("Fetch page B"));
    assert_eq!(
        tool_b.input.get("url").and_then(|v| v.as_str()),
        Some("https://example.com/b")
    );
}

#[test]
fn failed_tool_done_keeps_server_receipt_instead_of_local_edit_diff() {
    use crate::protocol::ServerEvent;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("edit.txt");
    std::fs::write(&file, "original\n").unwrap();
    for event in [
        ServerEvent::ToolStart {
            id: "e".into(),
            name: "edit".into(),
        },
        ServerEvent::ToolInput {
            id: Some("e".into()),
            delta: serde_json::json!({"file_path": file}).to_string(),
        },
        ServerEvent::ToolExec {
            id: "e".into(),
            name: "edit".into(),
        },
    ] {
        app.handle_server_event(event, &mut remote);
    }
    std::fs::write(&file, "unrelated local change\n").unwrap();
    let receipt = "Error: old text not found\nExpected: original";
    app.handle_server_event(
        ServerEvent::ToolDone {
            id: "e".into(),
            name: "edit".into(),
            output: receipt.into(),
            error: Some("edit failed".into()),
        },
        &mut remote,
    );
    let row = app.display_messages().last().unwrap();
    assert_eq!(row.content, receipt);
    assert!(row.duration_secs.is_some());
    assert!(app.streaming_tool_calls().is_empty());
    // The failed call consumed its snapshot, even though it did not render it.
    assert_eq!(remote.handle_tool_done("e", "edit", "done"), "[edit] done");
}

#[test]
fn failed_tool_done_replay_uses_error_only_when_output_is_blank() {
    use crate::protocol::ServerEvent;
    use crate::replay::ReplayEvent;
    let mut app = create_test_app();
    let mut remote = crate::tui::backend::ReplayRemoteState::default();
    let mut turn = 0;
    let partial = "Error: outcome unknown\n\n--- [1] read ---\nfirst result\n\n--- [2] edit ---\nError: interrupted";
    let timed = "[tool timing: duration=2.4s]\nFailed: access denied";
    let header = "[tool timing: duration=1.5s]\n";
    let wrapped = "[grep] [Error] search failed";
    let missing = "Error: No diagnostic captured";
    for (name, output, error, expected, duration) in [
        ("read", " \n\t", "file missing", "Error: file missing", None),
        ("agentgrep", "error: denied", "", "Error: denied", None),
        ("bash", "", "Error: exited", "Error: exited", None),
        ("grep", wrapped, "", wrapped, None),
        ("batch", partial, "Error: outcome unknown", partial, None),
        ("edit", timed, timed, timed, Some(2.4)),
        ("write", header, "disk full", "Error: disk full", Some(1.5)),
        ("glob", header, "", missing, Some(1.5)),
    ] {
        crate::tui::app::replay::apply_replay_event(
            &mut app,
            &mut remote,
            &ReplayEvent::Server(ServerEvent::ToolDone {
                id: name.into(),
                name: name.into(),
                output: output.into(),
                error: Some(error.into()),
            }),
            &mut turn,
            None,
        );
        let row = app.display_messages().last().unwrap();
        assert_eq!(row.content, expected);
        assert_eq!(row.duration_secs, duration);
        if name != "batch" {
            let tool = row.tool_data.as_ref().unwrap();
            let reason =
                jcode_tui_tool_display::failure_reason_for_call(name, &tool.input, &row.content);
            assert!(reason.is_some(), "unmarked {name} failure: {}", row.content);
        }
    }
}

#[test]
fn test_keyed_tool_inputs_interleave_in_remote_events() {
    use crate::protocol::ServerEvent;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    for event in [
        ServerEvent::ToolStart {
            id: "a".into(),
            name: "read".into(),
        },
        ServerEvent::ToolInput {
            id: Some("a".into()),
            delta: r#"{"file_path":"a","intent":"Read "#.into(),
        },
        ServerEvent::ToolStart {
            id: "b".into(),
            name: "read".into(),
        },
        ServerEvent::ToolInput {
            id: Some("b".into()),
            delta: r#"{"file_path":"b","intent":"Read B"}"#.into(),
        },
        ServerEvent::ToolInput {
            id: Some("a".into()),
            delta: r#"A"}"#.into(),
        },
        ServerEvent::ToolExec {
            id: "a".into(),
            name: "read".into(),
        },
        ServerEvent::ToolExec {
            id: "b".into(),
            name: "read".into(),
        },
    ] {
        app.handle_server_event(event, &mut remote);
    }
    for (id, intent) in [("a", "Read A"), ("b", "Read B")] {
        let tool = app
            .streaming_tool_calls
            .iter()
            .find(|tool| tool.id == id)
            .unwrap();
        assert_eq!(tool.input["file_path"], id);
        assert_eq!(tool.intent.as_deref(), Some(intent));
    }
}

/// Send the events the server emits for one provider-native web search row.
fn send_native_search_row(
    app: &mut App,
    remote: &mut crate::tui::backend::RemoteConnection,
    id: &str,
    query: &str,
) {
    use crate::protocol::ServerEvent;
    app.handle_server_event(
        ServerEvent::ToolStart {
            id: id.to_string(),
            name: "web_search".to_string(),
        },
        remote,
    );
    app.handle_server_event(
        ServerEvent::ToolInput {
            id: Some(id.to_string()),
            delta: format!(r#"{{"query":"{query}"}}"#),
        },
        remote,
    );
    app.handle_server_event(
        ServerEvent::ToolExec {
            id: id.to_string(),
            name: "web_search".to_string(),
        },
        remote,
    );
    app.handle_server_event(
        ServerEvent::ToolDone {
            id: id.to_string(),
            name: "web_search".to_string(),
            output: "1. Rust\n   https://www.rust-lang.org/".to_string(),
            error: None,
        },
        remote,
    );
}

fn native_search_rows(app: &App) -> usize {
    app.display_messages()
        .iter()
        .filter(|dm| {
            dm.tool_data
                .as_ref()
                .is_some_and(|td| td.name == "web_search")
        })
        .count()
}

#[test]
fn test_retry_rollback_discards_native_search_rows_from_aborted_attempt() {
    // A hosted web search completes mid-response. If the stream then fails and
    // the server retries from the top, the retry is a fresh sample with new
    // srvtoolu_ ids, so the aborted attempt's row must be rolled back too or
    // the transcript shows the search twice.
    use crate::protocol::ServerEvent;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // A completed local tool from earlier in the turn is a fence the rollback
    // must never cross.
    app.handle_server_event(
        ServerEvent::ToolStart {
            id: "toolu_earlier".to_string(),
            name: "bash".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        ServerEvent::ToolDone {
            id: "toolu_earlier".to_string(),
            name: "bash".to_string(),
            output: "ok".to_string(),
            error: None,
        },
        &mut remote,
    );
    let baseline = app.display_messages().len();

    // Attempt 1: text, native search, more text, then a transport fault.
    app.handle_server_event(
        ServerEvent::TextDelta {
            text: "Let me search. ".to_string(),
        },
        &mut remote,
    );
    send_native_search_row(&mut app, &mut remote, "srvtoolu_attempt1", "rust");
    app.handle_server_event(
        ServerEvent::TextDelta {
            text: "Partial answer".to_string(),
        },
        &mut remote,
    );
    assert_eq!(native_search_rows(&app), 1);
    app.handle_server_event(
        ServerEvent::RetryRollback { attempt: 1, max: 3 },
        &mut remote,
    );

    assert_eq!(
        native_search_rows(&app),
        0,
        "aborted attempt's native search row must be rolled back"
    );
    assert_eq!(app.display_messages().len(), baseline);
    assert!(
        app.display_messages().iter().any(|dm| dm
            .tool_data
            .as_ref()
            .is_some_and(|td| td.id == "toolu_earlier")),
        "rollback must not remove completed local tool rows"
    );

    // Attempt 2 replays with a fresh id: exactly one row remains.
    app.handle_server_event(
        ServerEvent::TextDelta {
            text: "Let me search. ".to_string(),
        },
        &mut remote,
    );
    send_native_search_row(&mut app, &mut remote, "srvtoolu_attempt2", "rust");
    assert_eq!(native_search_rows(&app), 1);
}

#[test]
fn test_native_search_rows_from_completed_attempt_survive_later_rollback() {
    // Native rows belong to the attempt that produced them. Once a local tool
    // result fences them off, a rollback of a later attempt must keep them.
    use crate::protocol::ServerEvent;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    send_native_search_row(&mut app, &mut remote, "srvtoolu_done", "rust");
    app.handle_server_event(
        ServerEvent::ToolStart {
            id: "toolu_bash".to_string(),
            name: "bash".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        ServerEvent::ToolDone {
            id: "toolu_bash".to_string(),
            name: "bash".to_string(),
            output: "ok".to_string(),
            error: None,
        },
        &mut remote,
    );
    app.handle_server_event(
        ServerEvent::TextDelta {
            text: "next attempt text".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        ServerEvent::RetryRollback { attempt: 1, max: 3 },
        &mut remote,
    );
    assert_eq!(native_search_rows(&app), 1);
}
