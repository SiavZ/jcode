// Purpose: Replay text, reasoning, tool output, usage, failure and retry retraction within one turn.
// Invariants: Keep only the latest usage snapshot and remove retracted text from the final response.
// Outbound module/file tree:
// crates/jcode-sdk/tests/client_behavior/turns.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/lib.rs
// └── crates/jcode-sdk/tests/client_behavior.rs
use super::*;

#[test]
fn run_sends_mixed_image_and_video_attachments() {
    let (sent, received) = channel();
    let client = fake_harness(move |frame, writer| {
        let ApiRequest::SendMessage {
            session_id, images, ..
        } = &frame.request
        else {
            panic!("expected a message");
        };
        sent.send(images.clone()).unwrap();
        push(
            ApiEvent::MessageAccepted {
                session_id: session_id.clone(),
            },
            writer,
        );
        push(
            ApiEvent::TurnDone {
                session_id: session_id.clone(),
                success: None,
                stop_reason: None,
                pending_soft_interrupts: None,
            },
            writer,
        );
    });
    let images = vec![
        ("image/png".into(), "aW1hZ2U=".into()),
        ("video/webm".into(), "GkXfow==".into()),
    ];
    client
        .run(
            "s1",
            "Compare",
            jcode_sdk::RunOptions {
                images: images.clone(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        received.recv_timeout(Duration::from_secs(5)).unwrap(),
        images
    );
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
