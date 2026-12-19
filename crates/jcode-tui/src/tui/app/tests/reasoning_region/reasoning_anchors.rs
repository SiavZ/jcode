// Purpose: Follow paced deltas and anchored traces through tools, answers and scrolling.
// Invariants: Collect only stale offscreen traces and preserve the current trace while the user scrolls.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_anchors.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-render-core/src/reasoning.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: ratatui [test]
// └── external: tokio [test]
use super::*;

#[test]
fn multiple_reasoning_blocks_anchor_in_order_and_clear_next_prompt() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config (see sibling anchor/GC tests).
    with_reasoning_current_home(|| {
        // Each closed block anchors in the transcript flow, in order, and stays
        // readable for the whole turn. The next user prompt clears them all.
        let mut app = create_test_app();

        app.open_reasoning_region();
        app.append_reasoning_text("first block thinking\n");
        app.close_reasoning_region(None);
        app.append_streaming_text("Answer one.");
        app.commit_pending_streaming_assistant_message();

        app.open_reasoning_region();
        app.append_reasoning_text("second block thinking\n");
        app.close_reasoning_region(None);

        let reasoning_msgs: Vec<usize> = app
            .display_messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.role == "reasoning")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(
            reasoning_msgs.len(),
            2,
            "both traces anchor for the duration of the turn"
        );
        assert!(
            !app.streaming_text()
                .contains(jcode_tui_markdown::REASONING_SENTINEL),
            "no reasoning markup should linger in the stream: {:?}",
            app.streaming_text()
        );

        // The next prompt removes the turn's traces (ephemeral across turns).
        app.clear_turn_reasoning_traces();
        assert_eq!(
            app.display_messages
                .iter()
                .filter(|m| m.role == "reasoning")
                .count(),
            0,
            "next prompt clears the turn's anchored traces"
        );
        assert!(
            app.display_messages
                .iter()
                .any(|m| m.content.contains("Answer one.")),
            "committed answers survive trace cleanup"
        );
    });
}

#[test]
fn anchored_trace_never_moves_and_clears_on_next_prompt() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config and on ambient/info state
    // not leaking in from the developer's real ~/.jcode (other tests
    // write config overrides into the shared per-process test home).
    with_reasoning_current_home(|| {
        // Anchored traces are ordinary transcript entries: they keep their index
        // as later content is appended (no bottom-following, no hoisting) and are
        // removed when the next user prompt begins.
        let mut app = create_test_app();

        app.open_reasoning_region();
        app.append_reasoning_text("first trace\n");
        app.close_reasoning_region(None);

        let trace_idx = app
            .display_messages
            .iter()
            .position(|m| m.role == "reasoning")
            .expect("first trace anchored");

        // Later activity appends below; the trace index is unchanged.
        app.append_streaming_text("answer text");
        app.commit_pending_streaming_assistant_message();
        app.open_reasoning_region();
        app.append_reasoning_text("second trace\n");
        app.close_reasoning_region(None);

        assert_eq!(
            app.display_messages[trace_idx].role, "reasoning",
            "anchored trace must keep its transcript position"
        );
        assert!(
            app.display_messages[trace_idx]
                .content
                .contains("first trace"),
            "anchored trace content unchanged"
        );

        // Next prompt clears all of the turn's traces.
        app.clear_turn_reasoning_traces();
        assert_eq!(
            app.display_messages
                .iter()
                .filter(|m| m.role == "reasoning")
                .count(),
            0
        );
    });
}

#[test]
fn remote_reasoning_delta_burst_is_paced_not_dumped() {
    // Pacing only happens when reasoning is actually displayed. The global
    // default is `Off` (166e4444f), under which the delta is dropped and
    // nothing is ever buffered, so this must pin `Current` like its sibling
    // tests do.
    with_reasoning_current_home(|| {
        // A large provider reasoning burst must reveal over multiple paced frames
        // (via the segment-aware StreamBuffer), not pop in all at once. This is the
        // regression test for "reasoning mode feels choppy".
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;

        let burst = "x".repeat(400);
        app.handle_server_event(
            crate::protocol::ServerEvent::ReasoningDelta { text: burst },
            &mut remote,
        );

        // Only a small paced slice should be visible immediately; the rest stays
        // buffered and drains on subsequent redraw frames.
        let visible = app.streaming_text().matches('x').count();
        assert!(
            visible < 400,
            "reasoning burst must not dump in one frame, revealed {visible} chars"
        );
        assert!(
            !app.stream_buffer.is_empty(),
            "remainder must stay buffered for paced reveal"
        );

        // Draining the buffer (as the redraw tick does) eventually reveals it all.
        let ops = app.stream_buffer.flush();
        app.apply_stream_ops(ops);
        assert_eq!(app.streaming_text().matches('x').count(), 400);
    });
}

#[test]
fn remote_reasoning_then_text_preserves_order_through_paced_buffer() {
    // Interleaved reasoning -> answer must reveal in arrival order even though
    // both kinds now share one paced backlog: the reasoning region closes after
    // the last buffered reasoning char and before the first answer char.
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::ReasoningDelta {
            text: "thinking hard about this problem\n".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ReasoningDone {
            duration_secs: None,
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::TextDelta {
            text: "The answer is 42.".to_string(),
        },
        &mut remote,
    );

    // Drain whatever is still paced.
    let ops = app.stream_buffer.flush();
    app.apply_stream_ops(ops);

    // The reasoning region must be closed (current mode discards/retains it) and
    // the answer text must be present, unstyled, after it.
    assert!(!app.reasoning_streaming, "region must close before answer");
    let text = app.streaming_text();
    assert!(
        text.contains("The answer is 42."),
        "answer must reveal after reasoning: {text:?}"
    );
}

#[test]
fn anchored_trace_survives_tool_commit_and_answer_commit() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config and on ambient/info state
    // not leaking in from the developer's real ~/.jcode (other tests
    // write config overrides into the shared per-process test home).
    with_reasoning_current_home(|| {
        // Anchored traces are independent transcript entries: neither a tool-only
        // commit nor an answer commit touches them, so the thought stays readable
        // (and stationary) for the rest of the turn.
        let mut app = create_test_app();
        app.is_processing = true;

        app.open_reasoning_region();
        app.append_reasoning_text("pre-tool thinking\n");
        app.close_reasoning_region(None);
        assert_eq!(trace_count(&app), 1);

        // Tool-only commit (no streamed answer text).
        app.commit_pending_streaming_assistant_message();
        assert_eq!(
            trace_count(&app),
            1,
            "tool commit leaves the trace anchored"
        );

        // Answer commit.
        app.append_streaming_text("the final answer");
        app.commit_pending_streaming_assistant_message();
        assert_eq!(
            trace_count(&app),
            1,
            "answer commit leaves the trace anchored"
        );
        assert!(
            !app.display_messages
                .iter()
                .any(|m| m.role == "assistant" && m.content.contains("thought")),
            "no thought-summary residue may be committed"
        );
    });
}

fn trace_count(app: &App) -> usize {
    app.display_messages
        .iter()
        .filter(|m| m.role == "reasoning")
        .count()
}

#[test]
fn gc_dissolves_stale_traces_only_when_provably_offscreen() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config and on ambient/info state
    // not leaking in from the developer's real ~/.jcode (other tests
    // write config overrides into the shared per-process test home).
    with_reasoning_current_home(|| {
        // Stale traces (all but the most recent) are GC'd only once the transcript
        // has grown a full viewport past their anchor point, so removal can never
        // cause visible motion while tail-following.
        let mut app = create_test_app();
        app.is_processing = true;

        // Two traces: the first anchored when the transcript was 10 lines tall.
        crate::tui::ui::set_last_total_wrapped_lines(10);
        app.open_reasoning_region();
        app.append_reasoning_text("old thought\n");
        app.close_reasoning_region(None);

        crate::tui::ui::set_last_total_wrapped_lines(40);
        app.open_reasoning_region();
        app.append_reasoning_text("current thought\n");
        app.close_reasoning_region(None);

        let viewport_h = 20u16;
        crate::tui::ui::record_layout_snapshot(
            ratatui::layout::Rect::new(0, 0, 80, viewport_h),
            None,
            None,
            None,
        );

        // Transcript hasn't grown enough yet: 25 - 10 = 15 <= 20 + 2 margin.
        crate::tui::ui::set_last_total_wrapped_lines(25);
        assert!(!app.gc_offscreen_reasoning_traces());
        assert_eq!(trace_count(&app), 2, "no GC while possibly on screen");

        // Transcript grew a viewport past the first anchor: 40 - 10 = 30 > 22.
        crate::tui::ui::set_last_total_wrapped_lines(40);
        assert!(app.gc_offscreen_reasoning_traces());
        assert_eq!(trace_count(&app), 1, "stale off-screen trace dissolved");
        assert!(
            app.display_messages
                .iter()
                .any(|m| m.role == "reasoning" && m.content.contains("current thought")),
            "the most recent trace always survives"
        );
    });
}

#[test]
fn gc_never_runs_while_user_scrolled_up() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config and on ambient/info state
    // not leaking in from the developer's real ~/.jcode (other tests
    // write config overrides into the shared per-process test home).
    with_reasoning_current_home(|| {
        let mut app = create_test_app();
        app.is_processing = true;

        crate::tui::ui::set_last_total_wrapped_lines(10);
        app.open_reasoning_region();
        app.append_reasoning_text("old thought\n");
        app.close_reasoning_region(None);
        app.open_reasoning_region();
        app.append_reasoning_text("current thought\n");
        app.close_reasoning_region(None);

        crate::tui::ui::record_layout_snapshot(
            ratatui::layout::Rect::new(0, 0, 80, 20),
            None,
            None,
            None,
        );
        crate::tui::ui::set_last_total_wrapped_lines(200);

        // Scrolled up: the user may be reading the old trace; never remove it.
        app.auto_scroll_paused = true;
        assert!(!app.gc_offscreen_reasoning_traces());
        assert_eq!(trace_count(&app), 2);

        // Back at the tail: GC may proceed.
        app.auto_scroll_paused = false;
        assert!(app.gc_offscreen_reasoning_traces());
        assert_eq!(trace_count(&app), 1);
    });
}

#[test]
fn gc_keeps_single_trace_indefinitely() {
    // Hermetic JCODE_HOME: these assertions depend on the default
    // `reasoning_display = "current"` config and on ambient/info state
    // not leaking in from the developer's real ~/.jcode (other tests
    // write config overrides into the shared per-process test home).
    with_reasoning_current_home(|| {
        // With only one (current) trace there is nothing stale to collect, no
        // matter how much the transcript grows.
        let mut app = create_test_app();
        app.is_processing = true;

        crate::tui::ui::set_last_total_wrapped_lines(10);
        app.open_reasoning_region();
        app.append_reasoning_text("only thought\n");
        app.close_reasoning_region(None);

        crate::tui::ui::record_layout_snapshot(
            ratatui::layout::Rect::new(0, 0, 80, 20),
            None,
            None,
            None,
        );
        crate::tui::ui::set_last_total_wrapped_lines(500);
        assert!(!app.gc_offscreen_reasoning_traces());
        assert_eq!(trace_count(&app), 1, "the current thought is never GC'd");
    });
}
