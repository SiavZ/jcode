// Purpose: Compare continued, edited and replaced native turns against retained history fingerprints.
// Invariants: Treat changed or unseen content as a history gap even when its visible text is unchanged.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/history_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── external: serde_json [test]
// └── external: std [test]
//! Unit checks for retained-child checkpoints and their memory limits.

use super::*;
use jcode_message_types::CacheControl;
use serde_json::json;

fn native_text(text: &str) -> NativeHistory {
    let mut native = NativeHistory::default();
    native.observe(&StreamEvent::TextDelta(text.into()));
    native
}

fn message(role: Role, content: Vec<ContentBlock>) -> Message {
    Message {
        role,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

/// A finished tool round: the call, then its result.
fn native_round(native: &mut NativeHistory, id: &str) {
    native_result(native, id, "output");
}

fn native_result(native: &mut NativeHistory, id: &str, output: &str) {
    for event in [
        StreamEvent::ToolUseStart {
            id: id.into(),
            name: "Read".into(),
        },
        StreamEvent::ToolInputDelta("{}".into()),
        StreamEvent::ToolUseEnd,
        StreamEvent::ToolResult {
            tool_use_id: id.into(),
            content: output.into(),
            is_error: false,
        },
    ] {
        native.observe(&event);
    }
}

#[test]
fn native_text_is_independent_of_stream_chunking() {
    let mut native = native_text("native ");
    native.observe(&StreamEvent::TextDelta("reply".into()));
    let seen = SeenHistory::new(&[Message::user("first")], native);
    assert_eq!(
        seen.missing_start(&[
            Message::user("first"),
            Message::assistant_text("native reply"),
            Message::user("next"),
        ]),
        Ok(2)
    );
}

#[test]
fn intervening_turns_start_after_the_exact_native_response() {
    let seen = SeenHistory::new(&[Message::user("first")], native_text("native reply"));
    let messages = [
        Message::user("first"),
        Message::assistant_text("native reply"),
        Message::user("foreign instruction"),
        Message::assistant_text("DIFFERENT_PROVIDER_RESPONSE"),
        Message::user("return"),
    ];
    assert_eq!(seen.missing_start(&messages), Ok(2));
    assert_eq!(
        seen.missing_start(&[
            Message::user("first"),
            Message::assistant_text("DIFFERENT_PROVIDER_RESPONSE"),
            Message::user("return"),
        ]),
        Err(Some(2))
    );
}

#[test]
fn prefix_edits_and_truncation_are_divergence() {
    let request = [
        Message::user("old"),
        Message::assistant_text("reply"),
        Message::user("first"),
    ];
    let seen = SeenHistory::new(&request, native_text("native reply"));
    assert_eq!(seen.missing_start(&request[..2]), Err(None));
    let mut edited = request.to_vec();
    edited[0] = Message::user("edited");
    edited.push(Message::assistant_text("native reply"));
    edited.push(Message::user("next"));
    assert_eq!(seen.missing_start(&edited), Err(None));
}

#[test]
fn changing_image_content_is_prefix_divergence() {
    let mut image = Message::user("look");
    image.content.push(ContentBlock::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    });
    let seen = SeenHistory::new(&[image.clone()], native_text("native reply"));
    if let ContentBlock::Image { data, .. } = &mut image.content[1] {
        *data = "BBBB".into();
    }
    assert_eq!(
        seen.missing_start(&[
            image,
            Message::assistant_text("native reply"),
            Message::user("next"),
        ]),
        Err(None)
    );
}

#[test]
fn cache_metadata_and_transient_reminders_do_not_restart_the_child() {
    let reminder = Message::user("<system-reminder>old clock</system-reminder>");
    let seen = SeenHistory::new(
        &[Message::user("first"), reminder],
        native_text("native reply"),
    );
    let mut first = Message::user("first");
    first.tool_duration_ms = Some(123);
    if let ContentBlock::Text { cache_control, .. } = &mut first.content[0] {
        *cache_control = Some(CacheControl::ephemeral(None));
    }
    assert_eq!(
        seen.missing_start(&[
            first,
            Message::assistant_text("native reply"),
            Message::user("next"),
            Message::user("<system-reminder>new clock</system-reminder>"),
        ]),
        Ok(2)
    );
    assert_eq!(
        seen.missing_start(&[
            Message::user("first"),
            Message::user("<system-reminder>tool continuation clock</system-reminder>"),
            Message::assistant_text("native reply"),
        ]),
        Ok(3)
    );
}

#[test]
fn consecutive_user_inputs_do_not_resend_the_previous_request() {
    let seen = SeenHistory::new(&[Message::user("first")], NativeHistory::default());
    let messages = [Message::user("first"), Message::user("second")];
    let start = seen.missing_start(&messages).unwrap();
    let input = crate::prompt::turn_input(&messages[start..]);
    assert_eq!(input.texts, vec!["second"]);
}

#[test]
fn native_tool_results_are_recognized_and_changed_results_diverge() {
    let mut native = native_text("done");
    for event in [
        StreamEvent::ToolUseStart {
            id: "tool-1".into(),
            name: "Read".into(),
        },
        StreamEvent::ToolInputDelta(json!({"file_path": "/x"}).to_string()),
        StreamEvent::ToolUseEnd,
        StreamEvent::ToolResult {
            tool_use_id: "tool-1".into(),
            content: "output".into(),
            is_error: false,
        },
    ] {
        native.observe(&event);
    }
    let seen = SeenHistory::new(&[Message::user("first")], native);
    let mut messages = vec![
        Message::user("first"),
        message(
            Role::Assistant,
            vec![
                ContentBlock::Text {
                    text: "done".into(),
                    cache_control: None,
                },
                ContentBlock::ToolUse {
                    id: "tool-1".into(),
                    name: "Read".into(),
                    input: json!({"file_path": "/x"}),
                    thought_signature: None,
                },
            ],
        ),
        message(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "tool-1".into(),
                content: "output".into(),
                is_error: None,
            }],
        ),
    ];
    assert_eq!(seen.missing_start(&messages), Ok(3));
    // jcode's message_timestamps header is presentation, not a changed result.
    if let ContentBlock::ToolResult { content, .. } = &mut messages[2].content[0] {
        *content = "[tool timing: start=a finish=b duration=1s] output".into();
    }
    assert_eq!(seen.missing_start(&messages), Ok(3));
    if let ContentBlock::ToolResult { content, .. } = &mut messages[2].content[0] {
        *content = "different provider output".into();
    }
    assert_eq!(seen.missing_start(&messages), Err(Some(3)));
}

/// jcode saves the first 512 KiB of a longer result and a note. The CLI read all
/// of it, which must not cost the session its checkpoint.
#[test]
fn a_result_jcode_cut_is_recognized_by_its_first_part() {
    // Three bytes a character, so a limit in bytes can fall inside one.
    let whole = "€".repeat(600_000);
    let mut native = NativeHistory::default();
    native_result(&mut native, "tool-1", &whole);
    let seen = SeenHistory::new(&[Message::user("first")], native);
    let start = |saved: &str| {
        let call = ContentBlock::ToolUse {
            id: "tool-1".into(),
            name: "Read".into(),
            input: json!({}),
            thought_signature: None,
        };
        seen.missing_start(&[
            Message::user("first"),
            message(Role::Assistant, vec![call]),
            Message::tool_result("tool-1", saved, false),
            Message::user("next"),
        ])
    };
    let kept = jcode_base::util::truncate_str(&whole, 512 * 1024);
    let cut = format!("{kept}\n\n[Tool output truncated by jcode]");
    assert_eq!(start(&whole), Ok(3));
    assert_eq!(start(&cut), Ok(3));
    assert_eq!(start(&format!("[tool timing: start=a] {cut}")), Ok(3));
    assert_eq!(start(&cut.replacen('€', "x", 1)), Err(Some(3)));
}

/// A file written in one call is part of the call's input. It must not cost the
/// session its checkpoint.
#[test]
fn a_large_tool_input_is_recognized() {
    let content = "x".repeat(2 * 1024 * 1024);
    let input = json!({"file_path": "/tmp/big", "content": content});
    let mut native = NativeHistory::default();
    native.observe(&StreamEvent::ToolUseStart {
        id: "tool-1".into(),
        name: "Write".into(),
    });
    let streamed = input.to_string();
    for part in streamed.as_bytes().chunks(4096) {
        let part = String::from_utf8(part.to_vec()).unwrap();
        native.observe(&StreamEvent::ToolInputDelta(part));
    }
    native.observe(&StreamEvent::ToolUseEnd);
    native.observe(&StreamEvent::ToolResult {
        tool_use_id: "tool-1".into(),
        content: "written".into(),
        is_error: false,
    });
    let seen = SeenHistory::new(&[Message::user("first")], native);
    let call = ContentBlock::ToolUse {
        id: "tool-1".into(),
        name: "Write".into(),
        input,
        thought_signature: None,
    };
    let messages = [
        Message::user("first"),
        message(Role::Assistant, vec![call]),
        Message::tool_result("tool-1", "written", false),
        Message::user("next"),
    ];
    assert_eq!(seen.missing_start(&messages), Ok(3));
}

#[test]
fn native_checkpoint_memory_is_capped_and_overflow_forces_reseeding() {
    let mut native = NativeHistory::default();
    for index in 0..=MAX_NATIVE_TOOLS {
        native_round(&mut native, &format!("tool-{index}"));
    }
    assert_eq!(native.results.len(), MAX_NATIVE_TOOLS);
    assert!(native.overflow);
    assert!(!native.recognizes(&[]));

    let mut native = NativeHistory::default();
    native.observe(&StreamEvent::ToolUseStart {
        id: "tool".into(),
        name: "Read".into(),
    });
    native.observe(&StreamEvent::ToolInputDelta(
        "x".repeat(MAX_TOOL_INPUT_BYTES + 1),
    ));
    assert!(native.pending_tool.is_none());
    assert!(native.overflow);

    let mut native = NativeHistory::default();
    native.observe(&StreamEvent::TextDelta("x".repeat(2 * 1024 * 1024)));
    assert_eq!(native.text.bytes, 2 * 1024 * 1024);
    assert!(native.tools.is_empty() && native.results.is_empty());
    assert!(std::mem::size_of_val(&native) < 512);
}

#[test]
fn an_errored_turn_is_recognized_by_what_jcode_saved_of_it_and_no_other_cut() {
    let turn = |errored: bool| {
        let mut native = native_text("saved ");
        native_round(&mut native, "tool-1");
        native.observe(&StreamEvent::TextDelta("dropped".into()));
        if errored {
            native.observe(&StreamEvent::Error {
                message: "limit".into(),
                retry_after_secs: None,
            });
        }
        SeenHistory::new(&[Message::user("first")], native)
    };
    let jcode = |text: &str| {
        [
            Message::user("first"),
            Message::assistant_text(text),
            Message::tool_result("tool-1", "output", false),
            Message::user("next"),
        ]
    };
    // jcode saved the round whose result arrived and dropped the rest.
    assert_eq!(turn(true).missing_start(&jcode("saved ")), Ok(3));
    assert_eq!(turn(true).missing_start(&jcode("saved dropped")), Ok(3));
    // A finished turn dropped nothing, and no other shorter text is accepted.
    assert_eq!(turn(false).missing_start(&jcode("saved ")), Err(Some(3)));
    assert_eq!(turn(true).missing_start(&jcode("sav")), Err(Some(3)));
    assert_eq!(turn(true).missing_start(&jcode("other ")), Err(Some(3)));
    assert_eq!(turn(true).missing_start(&jcode("")), Err(Some(3)));
}

/// What jcode saved of an errored turn is all of it. A saved round taken back
/// (a rewind into the turn) is a change, and so is any history once the CLI
/// went on after the error: jcode had stopped listening by then.
#[test]
fn an_errored_turn_missing_a_saved_round_or_continued_after_the_error_is_a_change() {
    let text = |text: &str| StreamEvent::TextDelta(text.into());
    let error = || StreamEvent::Error {
        message: "limit".into(),
        retry_after_secs: None,
    };
    let result = |id: &str| StreamEvent::ToolResult {
        tool_use_id: id.into(),
        content: "output".into(),
        is_error: false,
    };
    let seen = |events: &[StreamEvent]| {
        let mut native = NativeHistory::default();
        for event in events {
            match event {
                StreamEvent::ToolResult { tool_use_id, .. } => {
                    native_round(&mut native, tool_use_id)
                }
                event => native.observe(event),
            }
        }
        SeenHistory::new(&[Message::user("first")], native)
    };
    let jcode = |saved: &[Message]| {
        let mut messages = vec![Message::user("first")];
        messages.extend_from_slice(saved);
        messages.push(Message::user("next"));
        messages
    };
    let round = |id: &str| Message::tool_result(id, "output", false);
    let reply = Message::assistant_text("saved ");

    let two = seen(&[
        text("saved "),
        result("tool-1"),
        result("tool-2"),
        text("dropped"),
        error(),
    ]);
    let both = [reply.clone(), round("tool-1"), round("tool-2")];
    assert_eq!(two.missing_start(&jcode(&both)), Ok(4));
    let stamped = Message::tool_result("tool-2", "[tool timing: duration=1s] output", false);
    let both = [reply.clone(), round("tool-1"), stamped];
    assert_eq!(two.missing_start(&jcode(&both)), Ok(4));
    // The second round taken back, also with the first one there twice.
    let one = [reply.clone(), round("tool-1")];
    assert_eq!(two.missing_start(&jcode(&one)), Err(Some(3)));
    let twice = [reply, round("tool-1"), round("tool-1")];
    assert_eq!(two.missing_start(&jcode(&twice)), Err(Some(4)));

    // A turn that began with a tool call, its only saved round taken back.
    let tool_first = seen(&[result("tool-1"), text("dropped"), error()]);
    assert_eq!(tool_first.missing_start(&jcode(&[round("tool-1")])), Ok(2));
    assert_eq!(tool_first.missing_start(&jcode(&[])), Err(Some(1)));

    // The full text does not vouch for rounds taken back, whatever ended the turn.
    let textless = seen(&[result("tool-1"), result("tool-2"), error()]);
    assert_eq!(textless.missing_start(&jcode(&[])), Err(Some(1)));
    assert_eq!(textless.missing_start(&jcode(&both[1..])), Ok(3));
    let finished = seen(&[text("saved "), result("tool-1"), result("tool-2")]);
    assert_eq!(finished.missing_start(&jcode(&both)), Ok(4));
    assert_eq!(finished.missing_start(&jcode(&both[..2])), Err(Some(3)));

    // jcode saves no result of a call it was not shown in the same turn.
    let mut late = native_text("saved ");
    late.observe(&result("tool-of-an-earlier-turn"));
    let late = SeenHistory::new(&[Message::user("first")], late);
    let only_text = [Message::assistant_text("saved ")];
    assert_eq!(late.missing_start(&jcode(&only_text)), Ok(2));

    // The CLI retried after the error, whether or not that ended in one too.
    let retried = [text("first try"), error(), text(" replacement"), error()];
    assert_eq!(seen(&retried[..1]).missing_start(&jcode(&[])), Err(Some(1)));
    assert_eq!(seen(&retried[..2]).missing_start(&jcode(&[])), Ok(1));
    assert_eq!(seen(&retried[..3]).missing_start(&jcode(&[])), Err(Some(1)));
    assert_eq!(seen(&retried).missing_start(&jcode(&[])), Err(Some(1)));
}

#[test]
fn a_steer_taken_mid_turn_is_seen_but_an_unanswered_resend_is_new() {
    let steered = || {
        let mut native = native_text("before ");
        native.observe(&StreamEvent::SoftInterruptRelayed {
            content: "go left".into(),
            display_role: Some("user".into()),
            client_ids: vec![],
        });
        native.observe(&StreamEvent::TextDelta("after".into()));
        SeenHistory::new(&[Message::user("first")], native)
    };
    let mut messages = vec![
        Message::user("first"),
        Message::assistant_text("before "),
        Message::user("[2026-12-25T10:00:00.000Z] go left"),
        Message::assistant_text("after"),
        Message::user("go left"),
    ];
    // The same words typed again later are a new prompt.
    assert_eq!(steered().missing_start(&messages), Ok(4));
    // A stop hid the injection from jcode and the user sent it again.
    messages.truncate(1);
    messages.push(Message::assistant_text("before after"));
    messages.push(Message::user("go left"));
    assert_eq!(steered().missing_start(&messages), Ok(2));
}

/// jcode saves the reply so far when a steer starts, so that much is left of a
/// turn an error ends after it.
#[test]
fn an_errored_turn_keeps_what_jcode_saved_at_its_steer() {
    let mut native = native_text("before ");
    native.observe(&StreamEvent::SoftInterruptRelayed {
        content: "go left".into(),
        display_role: Some("user".into()),
        client_ids: vec![],
    });
    native.observe(&StreamEvent::TextDelta("dropped".into()));
    native.observe(&StreamEvent::Error {
        message: "limit".into(),
        retry_after_secs: None,
    });
    let seen = SeenHistory::new(&[Message::user("first")], native);
    let mut messages = vec![
        Message::user("first"),
        Message::assistant_text("before "),
        Message::user("go left"),
    ];
    // Nothing answered the steer, so the retry sends it again, and only it.
    assert_eq!(seen.missing_start(&messages), Ok(2));
    messages[1] = Message::assistant_text("edited ");
    assert_eq!(seen.missing_start(&messages), Err(Some(2)));
}
