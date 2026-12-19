// Purpose: Exercise unfinished reasoning, multibyte offsets, state transitions and display preferences.
// Invariants: Keep truncation on character boundaries and preserve transcript content when visibility changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_integrity.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-render-core/src/reasoning.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands/display.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// └── external: tokio [test]
use super::*;

#[test]
fn repro_reasoning_rendered_then_removed_when_turn_ends_open() {
    // These assertions describe `current` (live-then-anchored) reasoning, so
    // pin that mode: the global default became `Off` when show_thinking was
    // defaulted off for new users (166e4444f).
    with_reasoning_current_home(|| {
        // REPRO: a turn whose reasoning region is still open when `Done` arrives
        // (reasoning streamed, but no `ReasoningDone` and no answer text followed)
        // renders the reasoning live, then DROPS it on finish: `Done` commits via
        // `take_streaming_text` + `collapse_reasoning_for_commit`, which strips every
        // reasoning-sentinel line, and the region was never closed to anchor a trace.
        // Expected (correct) behavior: the live-rendered reasoning is preserved (as an
        // anchored trace) rather than rendered-then-removed.
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(1);

        // Reasoning streams in and renders live (dim+italic) in the stream buffer.
        app.handle_server_event(
            crate::protocol::ServerEvent::ReasoningDelta {
                text: "weighing the options before answering\n".to_string(),
            },
            &mut remote,
        );
        let ops = app.stream_buffer.flush();
        app.apply_stream_ops(ops);
        assert!(
            app.streaming_text()
                .contains(jcode_tui_markdown::REASONING_SENTINEL),
            "precondition: reasoning rendered live in the stream"
        );
        assert!(
            app.reasoning_streaming,
            "region open: no ReasoningDone sent"
        );

        // Turn ends with the region still open (no ReasoningDone, no answer text).
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);

        // The reasoning that was rendered live must not silently vanish on finish.
        let lingered_in_stream = app
            .streaming_text()
            .contains(jcode_tui_markdown::REASONING_SENTINEL);
        let anchored = app
            .display_messages
            .iter()
            .any(|m| m.role == "reasoning" && m.content.contains("weighing the options"));
        assert!(
            anchored || lingered_in_stream,
            "BUG: reasoning was rendered live then removed on turn finish; \
             display_messages={:?}, stream={:?}",
            app.display_messages
                .iter()
                .map(|m| (m.role.as_str(), m.content.as_str()))
                .collect::<Vec<_>>(),
            app.streaming_text(),
        );
    });
}

#[test]
fn open_reasoning_region_closed_at_turn_finish_is_anchored_not_dropped() {
    // These assertions describe `current` (live-then-anchored) reasoning, so
    // pin that mode: the global default became `Off` when show_thinking was
    // defaulted off for new users (166e4444f).
    with_reasoning_current_home(|| {
        // Mirrors the local turn loop's end-of-turn commit: when a turn finishes
        // with the reasoning region still open (reasoning streamed, but no answer
        // text and no explicit close), the finish path must close the region so the
        // live-rendered reasoning is anchored as a trace rather than silently
        // stripped by `collapse_reasoning_for_commit`.
        let mut app = create_test_app();
        app.is_processing = true;

        app.open_reasoning_region();
        app.append_reasoning_text("weighing the options before answering");
        assert!(app.reasoning_streaming, "precondition: region open");
        assert!(
            app.streaming_text()
                .contains(jcode_tui_markdown::REASONING_SENTINEL),
            "precondition: reasoning rendered live in the stream"
        );

        // End-of-turn commit path (matches turn.rs / Done handler): close any open
        // region first, then commit whatever remains.
        if app.reasoning_streaming {
            app.close_reasoning_region(None);
        }
        let _ = app.commit_pending_streaming_assistant_message();

        let anchored = app
            .display_messages
            .iter()
            .any(|m| m.role == "reasoning" && m.content.contains("weighing the options"));
        let lingered_in_stream = app
            .streaming_text()
            .contains(jcode_tui_markdown::REASONING_SENTINEL);
        assert!(
            anchored || lingered_in_stream,
            "reasoning rendered live must be preserved at turn finish; display_messages={:?}, stream={:?}",
            app.display_messages
                .iter()
                .map(|m| (m.role.as_str(), m.content.as_str()))
                .collect::<Vec<_>>(),
            app.streaming_text(),
        );
    });
}

#[test]
fn answer_text_appended_into_open_region_does_not_glue_next_reasoning() {
    // Regression: if answer text is appended while a reasoning region is still
    // open (a stale `reasoning_streaming` flag), the next reasoning chunk must
    // still be separated from the answer tail. Previously the answer ran
    // straight into the reasoning run with no break (e.g.
    // `...patch + build.Ah, I see what's happening now.`).
    let mut app = create_test_app();
    let sentinel = jcode_tui_markdown::REASONING_SENTINEL;

    app.open_reasoning_region();
    app.append_reasoning_text("first thinking\n");
    // Append real answer text directly (this path does not go through the close
    // marker), leaving the region flagged open if the invariant is not enforced.
    app.append_streaming_text("Say the word and I'll patch + build.");
    // Appending real answer text must have closed the open reasoning region so a
    // later `open_reasoning_region` re-inserts its separator.
    assert!(
        !app.reasoning_streaming,
        "appending real answer text must close the open reasoning region"
    );
    // More reasoning arrives (opens a fresh region).
    app.append_reasoning_text("Ah, I see what's happening now.");

    let text = app.streaming_text();
    // The answer tail must be separated from the next reasoning run: there must
    // not be answer text immediately followed by the opening reasoning emphasis.
    let glued = format!("build.*{sentinel}");
    assert!(
        !text.contains(&glued),
        "answer text must not be glued onto reasoning: {text:?}"
    );
}

/// Regression test for issues #632/#633/#635: a hard panic
/// (`assertion failed: self.is_char_boundary(new_len)`) inside
/// `strip_reasoning_partial_tail`.
///
/// The live reasoning tail's byte length is recorded against the buffer it was
/// appended to. When that buffer is replaced wholesale (a reconnect/resume
/// replays a server-side snapshot), the stale length no longer describes the
/// contents, and subtracting it lands at an arbitrary byte offset. With
/// multi-byte UTF-8 text in the buffer that offset falls mid-character and
/// `String::truncate` panics, killing the whole process.
#[test]
fn replace_streaming_text_resets_reasoning_tail_and_never_panics_on_multibyte() {
    let mut app = create_test_app();

    // Stream a reasoning tail so `reasoning_partial_len` is non-zero.
    app.open_reasoning_region();
    app.append_reasoning_text("thinking about the problem");
    assert!(
        app.reasoning_partial_len > 0,
        "expected a live reasoning tail to be recorded"
    );

    // A reconnect/resume replaces the buffer with a snapshot made of multi-byte
    // characters, shorter than the recorded tail length.
    app.replace_streaming_text("\u{6f22}\u{5b57}\u{1f600}".to_string());
    assert_eq!(
        app.reasoning_partial_len, 0,
        "replacing the stream must drop the stale reasoning tail length"
    );

    // Any subsequent reasoning delta strips the tail first. This is the call
    // that used to panic.
    app.append_reasoning_text("more thought");
    // Buffer is still valid UTF-8 and the process survived.
    assert!(app.streaming_text().contains("more thought"));
}

/// Directly exercise the boundary-safe truncation: even if a tail length is
/// somehow inconsistent with the buffer, stripping must not panic.
#[test]
fn strip_reasoning_partial_tail_snaps_to_char_boundary() {
    let mut app = create_test_app();
    // Two 3-byte characters: 6 bytes total.
    app.streaming.streaming_text = "\u{6f22}\u{5b57}".to_string();
    // Claim a 2-byte tail so new_len = 4, which is *not* a char boundary.
    app.reasoning_partial_len = 2;
    app.strip_reasoning_partial_tail();
    // Snapped down to 3: the first character survives intact, no panic.
    assert_eq!(app.streaming_text(), "\u{6f22}");
    assert_eq!(app.reasoning_partial_len, 0);
}

/// Sibling of the `strip_reasoning_partial_tail` hazard: `reasoning_block_start`
/// is also a byte offset recorded against an earlier state of the buffer, and
/// `split_off` panics on a non-boundary offset just like `truncate` does.
/// Clamping to the length alone does not prevent landing mid-character.
#[test]
fn anchor_current_reasoning_block_snaps_block_start_to_char_boundary() {
    with_reasoning_current_home(|| {
        let mut app = create_test_app();
        // Two 3-byte characters.
        app.streaming.streaming_text = "\u{6f22}\u{5b57}".to_string();
        // Offset 4 is within the buffer but inside the second character.
        app.reasoning_block_start = Some(4);
        app.reasoning_streaming = true;
        // Used to panic inside `split_off`.
        app.anchor_current_reasoning_block();
        // Buffer is still valid UTF-8 and no character was cut in half.
        assert!(
            app.streaming_text()
                .is_char_boundary(app.streaming_text().len())
        );
    });
}

/// State-space sweep over the streaming-reasoning operations, guarding the whole
/// class of bug behind #632/#633/#635 rather than the two instances that were
/// reported.
///
/// Both crashes came from a byte offset (`reasoning_partial_len`,
/// `reasoning_block_start`) recorded against one state of `streaming_text` and
/// then used to slice a later state of it. Individual regression tests pin the
/// two sequences that were actually observed; they cannot show that no *other*
/// interleaving reaches the same slicing bug.
///
/// So drive every operation that reads or writes those offsets in
/// deterministic pseudo-random order, with heavily multi-byte payloads (so a
/// wrong offset lands mid-character rather than getting away with it), and
/// assert the buffer stays valid UTF-8 with the tail length never exceeding it.
/// A panic here is the failure; the assertions catch corruption that stops short
/// of panicking.
#[test]
fn reasoning_streaming_state_space_never_panics_or_desyncs() {
    // Multi-byte payloads: any off-by-one byte offset lands inside a character.
    const PAYLOADS: &[&str] = &[
        "\u{6f22}\u{5b57}",     // 3-byte CJK
        "\u{1f600}\u{1f601}",   // 4-byte emoji
        "caf\u{e9} na\u{ef}ve", // 2-byte accents
        "a\u{6f22}b\u{1f600}c", // mixed widths
        "line one\nline two",   // newline commits a reasoning line
        "",                     // empty delta
        "   ",                  // whitespace-only
    ];

    let mut app = create_test_app();
    // xorshift keeps this deterministic: a failure is always reproducible.
    let mut rng: u64 = 0x9E3779B97F4A7C15;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };

    for step in 0..4000u32 {
        let payload = PAYLOADS[(next() % PAYLOADS.len() as u64) as usize];
        match next() % 7 {
            0 => app.open_reasoning_region(),
            1 => app.append_reasoning_text(payload),
            2 => app.close_reasoning_region(None),
            3 => app.append_streaming_text(payload),
            // The operation that caused the real bug: swap the buffer while an
            // offset into the previous buffer may still be recorded.
            4 => app.replace_streaming_text(payload.to_string()),
            5 => {
                let _ = app.take_streaming_text();
            }
            _ => app.strip_reasoning_partial_tail(),
        }

        // Invariant 1: the buffer is always valid UTF-8 at a character boundary.
        let text = app.streaming_text();
        assert!(
            text.is_char_boundary(text.len()),
            "step {step}: streaming_text ended mid-character"
        );
        // Invariant 2: the recorded tail can never claim more bytes than exist,
        // which is what made `len() - partial_len` land at a bogus offset.
        assert!(
            app.reasoning_partial_len <= text.len(),
            "step {step}: reasoning_partial_len {} exceeds buffer len {}",
            app.reasoning_partial_len,
            text.len()
        );
        // Invariant 2b: the tail must describe the *current* buffer, not a
        // previous one. The slice point it implies has to be a real character
        // boundary on its own merits. Without this, a stale length survives a
        // buffer swap and is only rescued by the defensive snap downstream,
        // which hides the desync instead of preventing it.
        let implied = text.len() - app.reasoning_partial_len;
        assert!(
            text.is_char_boundary(implied),
            "step {step}: tail len {} implies non-boundary slice at {implied} in {text:?}",
            app.reasoning_partial_len
        );
        // Invariant 3: a recorded block start must be a real boundary in the
        // current buffer, since `anchor_current_reasoning_block` splits there.
        if let Some(start) = app.reasoning_block_start {
            assert!(
                start <= text.len(),
                "step {step}: reasoning_block_start {start} exceeds buffer len {}",
                text.len()
            );
        }
    }
}

#[test]
fn thinking_display_help_describes_current_mode_accurately() {
    let mut app = create_test_app();
    assert!(crate::tui::app::commands::handle_display_settings_command(
        &mut app,
        "/thinking-display"
    ));
    let last = app
        .display_messages
        .last()
        .expect("help message should be pushed");
    assert!(
        last.content.contains("anchored in place while reading"),
        "expected updated current mode description, got: {}",
        last.content
    );
    assert!(
        !last.content.contains("collapse it once a tool runs"),
        "stale current mode description should be removed, got: {}",
        last.content
    );
}

#[test]
fn apply_reasoning_display_mode_immediately_hides_and_restores_transcript_thinking() {
    with_reasoning_current_home(|| {
        let mut app = create_test_app();
        let sentinel = jcode_tui_markdown::REASONING_SENTINEL;

        // Seed persisted session history with a reasoning trace + answer.
        app.session.add_message(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: "hello".to_string(),
                cache_control: None,
            }],
        );
        app.session.add_message(
            crate::message::Role::Assistant,
            vec![
                crate::message::ContentBlock::ReasoningTrace {
                    text: "deep thought".to_string(),
                },
                crate::message::ContentBlock::Text {
                    text: "final answer".to_string(),
                    cache_control: None,
                },
            ],
        );

        // Seed displayed transcript with both standalone reasoning and embedded reasoning.
        app.push_display_message(DisplayMessage::reasoning(
            jcode_tui_markdown::reasoning_line_markup("anchored thought"),
        ));
        let mut embedded = jcode_tui_markdown::reasoning_line_markup("embedded thought");
        embedded.push_str("\nfinal answer");
        app.push_display_message(DisplayMessage::assistant(embedded));

        let version_before = app.display_messages_version;
        assert!(crate::tui::app::commands::handle_display_settings_command(
            &mut app,
            "/thinking-display off"
        ));
        assert_ne!(app.display_messages_version, version_before);
        assert!(
            app.display_messages
                .iter()
                .all(|m| m.effective_role() != "reasoning" && !m.content.contains(sentinel)),
            "switching to off must immediately hide all displayed thinking: {:?}",
            app.display_messages
        );
        assert!(
            app.display_messages
                .iter()
                .any(|m| m.effective_role() == "assistant" && m.content.contains("final answer")),
            "normal answer text must be preserved"
        );

        // Switching to Full re-renders persisted session thinking immediately
        // and keeps the confirmation system notice at the end.
        assert!(crate::tui::app::commands::handle_display_settings_command(
            &mut app,
            "/thinking-display full"
        ));
        assert!(
            app.display_messages
                .iter()
                .any(|m| m.content.contains("deep thought") && m.content.contains(sentinel)),
            "switching to full must immediately restore persisted thinking: {:?}",
            app.display_messages
        );
        let expected_notice = format!(
            "Saved thinking display: {}",
            crate::config::ReasoningDisplayMode::Full.label()
        );
        assert!(
            app.display_messages
                .last()
                .is_some_and(|m| m.content.contains(&expected_notice)),
            "confirmation notice should stay visible after immediate transcript refresh: {:?}",
            app.display_messages.last()
        );
    });
}
