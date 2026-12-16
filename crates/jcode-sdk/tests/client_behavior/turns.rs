// Purpose: Replay text, reasoning, tool output, usage, failure and retry retraction within one turn.
// Invariants: Keep only the latest usage snapshot and remove retracted text from the final response.
// Outbound module/file tree:
// crates/jcode-sdk/tests/client_behavior/turns.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/lib.rs
// └── crates/jcode-sdk/tests/client_behavior.rs
use super::*;

/// `run` collects one turn: text, reasoning, tool calls, usage. The turn ends
/// on `turn_done` rather than on the stream closing.
#[test]
fn run_collects_one_turn() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::SendMessage { session_id, .. } = &frame.request {
            let s = session_id.clone();
            push(
                ApiEvent::MessageAccepted {
                    session_id: s.clone(),
                },
                writer,
            );
            push(
                ApiEvent::ReasoningDelta {
                    session_id: s.clone(),
                    text: "thinking".to_string(),
                },
                writer,
            );
            push(
                ApiEvent::TextDelta {
                    message_id: None,
                    session_id: s.clone(),
                    text: "hello ".to_string(),
                },
                writer,
            );
            push(
                ApiEvent::ToolDone {
                    session_id: s.clone(),
                    call_id: "c1".to_string(),
                    name: "bash".to_string(),
                    output: "ok".to_string(),
                    error: None,
                },
                writer,
            );
            push(
                ApiEvent::TextDelta {
                    message_id: None,
                    session_id: s.clone(),
                    text: "world".to_string(),
                },
                writer,
            );
            push(
                ApiEvent::TokenUsage {
                    session_id: s.clone(),
                    input: 10,
                    output: 5,
                    cache_read_input: Some(2),
                    cache_creation_input: Some(3),
                    effective_budget: None,
                },
                writer,
            );
            push(
                ApiEvent::TurnDone {
                    session_id: s,
                    success: None,
                    stop_reason: None,
                    pending_soft_interrupts: None,
                },
                writer,
            );
        }
    });

    let turn = client
        .run("s1", "hi", Default::default())
        .expect("the turn must complete");
    assert_eq!(turn.text, "hello world");
    assert_eq!(turn.final_text, "hello world");
    assert!(turn.messages.is_empty());
    assert_eq!(turn.reasoning, "thinking");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].name, "bash");
    let usage = turn.usage.expect("usage");
    assert_eq!(usage.input, 10);
    assert_eq!(usage.output, 5);
    assert_eq!(usage.cache_read_input, Some(2));
    assert_eq!(usage.cache_creation_input, Some(3));
}

#[test]
fn run_usage_is_latest_call_and_does_not_retain_previous_cache_counters() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::SendMessage { session_id, .. } = &frame.request {
            for (input, cache_read_input, cache_creation_input) in
                [(10, Some(2), Some(3)), (20, None, None)]
            {
                push(
                    ApiEvent::TokenUsage {
                        session_id: session_id.clone(),
                        input,
                        output: 5,
                        cache_read_input,
                        cache_creation_input,
                        effective_budget: None,
                    },
                    writer,
                );
            }
            push(
                ApiEvent::TurnDone {
                    session_id: session_id.clone(),
                    success: None,
                    stop_reason: None,
                    pending_soft_interrupts: None,
                },
                writer,
            );
        }
    });
    let usage = client
        .run("s1", "hi", Default::default())
        .expect("the turn must complete")
        .usage
        .expect("usage");
    assert_eq!(usage.input, 20);
    assert_eq!(usage.output, 5);
    assert_eq!(usage.cache_read_input, None);
    assert_eq!(usage.cache_creation_input, None);
}

/// An error mid-turn fails `run` rather than hanging: the harness sends `error`
/// *instead of* `done`, so a client waiting only for `turn_done` waits forever.
#[test]
fn an_error_mid_turn_fails_the_run_instead_of_hanging() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::SendMessage { session_id, .. } = &frame.request {
            push(
                ApiEvent::MessageAccepted {
                    session_id: session_id.clone(),
                },
                writer,
            );
            push(
                ApiEvent::Error {
                    code: jcode_harness_api::ErrorCode::Internal,
                    message: "provider exploded".to_string(),
                },
                writer,
            );
        }
    });
    let error = client
        .run("s1", "hi", Default::default())
        .expect_err("must fail");
    assert_eq!(error.code(), "internal");
    assert!(error.message.contains("provider exploded"));
}

#[test]
fn run_collects_framed_final_answer_and_retracts_completed_retry_output() {
    let client = fake_harness(|frame, writer| {
        if matches!(frame.request, ApiRequest::SendMessage { .. }) {
            reply(frame, ApiEvent::Ok, writer);
            for (id, chunks) in [
                ("narration", vec!["Checking", " logs"]),
                ("retry", vec!["wrong"]),
                ("answer", vec!["The cause is ", "the retry loop."]),
            ] {
                for text in chunks {
                    push(
                        ApiEvent::TextDelta {
                            session_id: "s1".into(),
                            message_id: Some(id.into()),
                            text: text.into(),
                        },
                        writer,
                    );
                    push(
                        ApiEvent::ReasoningDelta {
                            session_id: "s1".into(),
                            text: "thinking".into(),
                        },
                        writer,
                    );
                }
                push(
                    ApiEvent::TextDone {
                        session_id: "s1".into(),
                        message_id: Some(id.into()),
                    },
                    writer,
                );
            }
            push(
                ApiEvent::TextReplace {
                    session_id: "s1".into(),
                    message_id: Some("retry".into()),
                    text: "".into(),
                },
                writer,
            );
            push(
                ApiEvent::TurnDone {
                    session_id: "s1".into(),
                    success: None,
                    stop_reason: None,
                    pending_soft_interrupts: None,
                },
                writer,
            );
        }
    });
    let result = client.run("s1", "diagnose", Default::default()).unwrap();
    assert_eq!(result.text, "Checking logsThe cause is the retry loop.");
    assert_eq!(result.final_text, "The cause is the retry loop.");
    assert_eq!(result.messages.len(), 2);
    assert_eq!(result.messages[0].message_id.as_deref(), Some("narration"));
}
