// Purpose: Check that late, failed and lost tool receipts survive inline recovery.
// Invariants: A tool with a receipt or a lost worker never runs again, also after a reload.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_recovery_tests/tool_receipts.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── crates/jcode-tool-types/src/recovery.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn session_metadata_does_not_hide_late_sdk_receipts() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let script = Script::new(
        Mode::Sdk,
        vec![
            start("selfdev"),
            StreamEvent::ToolUseEnd,
            end(),
            StreamEvent::SessionId("session".into()),
            StreamEvent::ToolResult {
                tool_use_id: "one".into(),
                content: "late error".into(),
                is_error: true,
            },
        ],
    );
    let (app, result) = run(&script, 0, 1).await;
    result.unwrap();
    assert!(app.session.messages.iter().flat_map(|m| &m.content).any(|block| {
        matches!(block, ContentBlock::ToolResult { content, is_error: Some(true), .. } if content == "late error")
    }));
}

#[tokio::test]
async fn sdk_error_receipt_survives_rollback_and_is_never_run_locally() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for mode in [Mode::Raw, Mode::Relay, Mode::Sdk] {
        for last in [end(), fault(), rollback()] {
            let rolled_back = matches!(last, StreamEvent::RetryRollback { .. });
            let success = matches!(last, StreamEvent::MessageEnd { .. })
                || (mode == Mode::Relay && rolled_back);
            let mut events = vec![
                start("selfdev"),
                StreamEvent::ToolUseEnd,
                StreamEvent::ToolResult {
                    tool_use_id: "one".into(),
                    content: "already attempted".into(),
                    is_error: true,
                },
                StreamEvent::TextDelta("draft".into()),
                last,
            ];
            if rolled_back {
                events.extend([StreamEvent::TextDelta("recovered".into()), end()]);
            }
            let (app, result) = run(&Script::new(mode, events), 0, 1).await;
            assert_eq!(result.is_ok(), success, "{result:?}");
            let blocks: Vec<_> = app
                .session
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .collect();
            assert_eq!(blocks.iter().filter(|block| matches!(block, ContentBlock::ToolResult { tool_use_id, content, is_error: Some(true) } if tool_use_id == "one" && content == "already attempted")).count(), 1);
            if rolled_back {
                assert!(
                    !blocks
                        .iter()
                        .any(|b| matches!(b, ContentBlock::Text { text, .. } if text == "draft"))
                );
            }
        }
    }
}

#[tokio::test]
async fn relay_rollback_keeps_receipt_but_not_a_sibling_draft_or_failed_session_id() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let script = Script::new(
        Mode::Relay,
        vec![
            start("inline_probe"),
            StreamEvent::ToolUseEnd,
            StreamEvent::ToolUseStart {
                id: "draft".into(),
                name: "inline_probe".into(),
            },
            StreamEvent::ToolUseEnd,
            StreamEvent::ToolResult {
                tool_use_id: "one".into(),
                content: "done".into(),
                is_error: false,
            },
            StreamEvent::SessionId("discard".into()),
            rollback(),
            StreamEvent::TextDelta("final".into()),
            end(),
        ],
    );
    let (app, result) = run(&script, 0, 1).await;
    result.unwrap();
    let ids: Vec<_> = app
        .display_messages
        .iter()
        .filter_map(|row| row.tool_data.as_ref().map(|tc| tc.id.as_str()))
        .collect();
    assert_eq!(ids, ["one"]);
    assert_ne!(app.provider_session_id.as_deref(), Some("discard"));
}

#[tokio::test]
async fn lost_inline_worker_receipt_stops_siblings_and_survives_reload() {
    use crate::tool::remote_exec;
    use tokio::io::{AsyncBufReadExt, BufReader, duplex, split};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for callback in [false, true] {
        let input = serde_json::json!({"file_path":"fixture","content":"one"});
        let events = if callback {
            vec![
                StreamEvent::NativeToolCall {
                    request_id: "one".into(),
                    tool_name: "write".into(),
                    input,
                },
                native(),
                end(),
            ]
        } else {
            vec![
                start("write"),
                StreamEvent::ToolInputDelta(input.to_string()),
                StreamEvent::ToolUseEnd,
                StreamEvent::ToolUseStart {
                    id: "sibling".into(),
                    name: "inline_probe".into(),
                },
                StreamEvent::ToolUseEnd,
                end(),
            ]
        };
        let (tx, mut replies) = tokio::sync::mpsc::channel(2);
        let mut script = Script::new(if callback { Mode::Sdk } else { Mode::Raw }, events);
        script.sender = Some(tx);
        let (mut app, counter) = fixture(&script).await;
        let session = app.session.id.clone();
        let (local, peer) = duplex(8192);
        let (reader, writer) = split(local);
        remote_exec::attach_session_worker_stream(&session, reader, writer, None).await;
        let lose_reply = async move {
            let mut line = String::new();
            BufReader::new(peer).read_line(&mut line).await.unwrap();
            let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(frame["type"], "call");
            assert_eq!(frame["tool_call_id"], "one");
            assert_eq!(frame["name"], "write");
        };
        let mut events = futures::stream::pending();
        let (result, ()) = tokio::time::timeout(Duration::from_secs(8), async {
            tokio::join!(
                app.run_inline_turn(wait::InlineView::default(), &mut events, None),
                lose_reply
            )
        })
        .await
        .unwrap();
        remote_exec::unregister_session_worker(&session).await;
        let error = result.unwrap_err();
        assert!(error.is::<remote_exec::UnknownToolOutcome>(), "{error:#}");
        assert_eq!(script.requests.load(Ordering::SeqCst), 1);
        assert_eq!(counter.0.load(Ordering::SeqCst), 0);
        assert!(replies.try_recv().is_err());
        let saved = crate::session::Session::load(&session).unwrap();
        let results: Vec<_> = saved
            .messages
            .iter()
            .flat_map(|m| &m.content)
            .filter_map(|block| match block {
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error: Some(true),
                } => Some((tool_use_id.as_str(), content)),
                _ => None,
            })
            .collect();
        assert_eq!(results.len(), if callback { 1 } else { 2 });
        assert!(
            results
                .iter()
                .any(|&(id, text)| id == "one" && text.contains("outcome unknown"))
        );
        if !callback {
            assert!(
                results
                    .iter()
                    .any(|&(id, text)| id == "sibling" && text.contains("missing"))
            );
        }
    }
}

#[tokio::test]
async fn native_bridge_must_be_live_and_can_never_replay_or_repeat() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (closed, rx) = tokio::sync::mpsc::channel(1);
    drop(rx);
    let (full, _rx) = tokio::sync::mpsc::channel(1);
    full.try_send(NativeToolResult::success("prior".into(), "filled".into()))
        .unwrap();
    for sender in [None, Some(closed), Some(full)] {
        let mut script = Script::new(Mode::Raw, vec![native(), end()]);
        script.sender = sender;
        let (_, result) = run(&script, 0, 1).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains(INFERENCE_NO_REPLAY)
        );
    }
    for tail in [
        vec![native(), end()],
        vec![fault()],
        vec![rollback(), end()],
        vec![],
    ] {
        let (sender, mut rx) = tokio::sync::mpsc::channel(2);
        let mut script = Script::new(Mode::Raw, vec![native()]);
        script.events.extend(tail);
        script.sender = Some(sender);
        let (_, result) = run(&script, 1, 1).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains(INFERENCE_NO_REPLAY)
        );
        assert_eq!(rx.try_recv().unwrap().result.output.as_deref(), Some("ran"));
        assert!(rx.try_recv().is_err());
    }
}
