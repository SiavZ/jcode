// Purpose: Check speech cards and the duration and token labels of tool rows.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tool_render_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// └── crates/jcode-tui/src/tui/ui_tools.rs
//! Focused tool render regression tests.
use super::*;

#[test]
fn speak_card_displays_the_requested_text_not_queue_confirmation() {
    let msg = DisplayMessage::tool(
        "Held for local playback",
        crate::message::ToolCall {
            id: "v".into(),
            name: "speak".into(),
            input: serde_json::json!({"text":"Can you hear me?\n界\u{1b}[31mHello\u{1b}[0m"}),
            intent: Some("Answer microphone check".into()),
            thought_signature: None,
        },
    );
    let rows = render_tool_message(&msg, 36, crate::config::DiffDisplayMode::Off);
    let caption = rows
        .iter()
        .skip(1)
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        caption.contains("Can you hear me?") && caption.contains("界Hello"),
        "{caption}"
    );
    assert!(!caption.contains('\u{1b}') && !caption.contains("Held for local playback"));
}

#[test]
fn render_tool_message_groups_duration_and_tokens() {
    for name in [
        "bash",
        "read",
        "edit",
        "webfetch",
        "debug_socket",
        "unknown_tool",
    ] {
        for content in ["ok", "Error: failed"] {
            let mut msg = DisplayMessage::tool(
                content,
                crate::message::ToolCall {
                    id: "timed".into(),
                    name: name.into(),
                    input: serde_json::json!({}),
                    intent: Some("A completed tool call".into()),
                    thought_signature: None,
                },
            );
            msg.duration_secs = Some(2.4);
            let tokens =
                crate::util::format_approx_token_count(crate::util::estimate_tokens(content));
            for width in [32, 60, 120] {
                let lines = render_tool_message(&msg, width, crate::config::DiffDisplayMode::Off);
                let row = extract_line_text(&lines[0]);
                assert!(row.contains(&format!("2.4s, {tokens}")), "{name}: {row}");
                assert!(!row.contains("2.4s ·"), "{row}");
                assert!(lines[0].width() < width as usize, "{row}");
            }
        }
    }
}

#[test]
fn batch_subcall_groups_duration_and_tokens() {
    let tool = crate::message::ToolCall {
        id: "timed-child".into(),
        name: "read".into(),
        input: serde_json::json!({}),
        intent: Some("Read configuration".into()),
        thought_signature: None,
    };
    let line = crate::tui::ui::tools_ui::render_batch_subcall_line(
        &tool,
        "✓",
        rgb(100, 180, 100),
        50,
        Some(80),
        Some("[tool timing: duration=73ms] config content"),
    );
    let text = extract_line_text(&line);
    assert!(text.contains(" · 73ms, "), "{text}");
    assert!(text.ends_with(" tok"), "{text}");
    assert!(line.width() <= 80);
}

#[test]
fn tool_usage_label_handles_missing_and_legacy_duration() {
    use crate::tui::ui::tools_ui::tool_usage_label;
    assert_eq!(tool_usage_label("217 tok", None, "ok"), "217 tok");
    assert_eq!(tool_usage_label("217 tok", Some(0.0), "ok"), "0ms, 217 tok");
    assert_eq!(tool_usage_label("217 tok", Some(f32::NAN), "ok"), "217 tok");
    assert_eq!(
        tool_usage_label(
            "217 tok",
            None,
            "[tool timing: start=x finish=y duration=2.4s] ok"
        ),
        "2.4s, 217 tok"
    );
    assert_eq!(
        tool_usage_label("217 tok", None, "[tool timing: duration=1m 4s] ok"),
        "1m 4s, 217 tok"
    );
    assert_eq!(
        tool_usage_label("217 tok", None, "[tool timing: duration=73ms] ok"),
        "73ms, 217 tok"
    );
    assert_eq!(
        tool_usage_label("217 tok", None, "[tool timing: duration=NaNs] ok"),
        "217 tok"
    );
    assert_eq!(
        tool_usage_label("217 tok", None, "[tool timing: duration=invalid] ok"),
        "217 tok"
    );
}

#[test]
fn compact_tool_suffix_matches_card_label_for_legacy_and_explicit_times() {
    use crate::tui::ui::tools_ui::{tool_usage_label, tool_usage_suffix};
    let color = rgb(118, 118, 118);
    for output in ["ok", "[codemode] [tool timing: duration=1m 4s] result"] {
        for seconds in [None, Some(0.0), Some(2.4), Some(f32::NAN), Some(-1.0)] {
            let label = tool_usage_label("217 tok", seconds, output);
            let suffix = tool_usage_suffix("217 tok".into(), color, seconds, output);
            assert_eq!(extract_line_text(&suffix), format!(" · {label}"));
            assert_eq!(suffix.spans.last().unwrap().style.fg, Some(color));
        }
    }
}

/// Exercise the renderer directly: a warm message cache must never mask a
/// regression when opening a transcript full of compact tool rows.
#[test]
#[ignore = "manual cold transcript timing probe"]
fn cold_tool_transcript_benchmark() {
    let _guard = crate::tui::ui::render_state_test_lock();
    let line = "src/file.rs:185: let result = collect_result(value); let result = collect_result(value); let res\n";
    let body = format!(
        "[tool timing: start=x finish=y duration=2.4s]\n{}",
        line.repeat(35)
    );
    let messages: Vec<_> = (0..7_956)
        .map(|i| {
            let mut msg = DisplayMessage::tool(
                format!("{body} #{i}"),
                crate::message::ToolCall {
                    id: format!("test-tool-{i}"),
                    name: "codemode".into(),
                    input: serde_json::json!({"code": format!("{}return {i}", " ".repeat(790))}),
                    intent: Some(format!("Inspect project files and verify tool implementation and ensure test coverage remains acceptable #{i}")),
                    thought_signature: None,
                },
            );
            msg.duration_secs = (i % 40 != 0).then_some(2.4);
            msg
        })
        .collect();
    let start = std::time::Instant::now();
    for msg in &messages {
        let lines = render_tool_message(msg, 100, crate::config::DiffDisplayMode::Off);
        assert_eq!(std::hint::black_box(lines).len(), 1);
    }
    eprintln!(
        "{} uncached compact tool rows: {:?}",
        messages.len(),
        start.elapsed()
    );
}

#[test]
fn render_tool_message_colors_duration_independently_from_tokens() {
    for (seconds, duration_color) in [
        (0.42, rgb(118, 118, 118)),
        (9.99, rgb(118, 118, 118)),
        (10.0, rgb(214, 184, 92)),
        (59.99, rgb(214, 184, 92)),
        (60.0, rgb(224, 118, 118)),
    ] {
        for content in ["ok".to_owned(), "x".repeat(48_000)] {
            let mut msg = DisplayMessage::tool(
                content,
                crate::message::ToolCall {
                    id: "independent-metrics".into(),
                    name: "read".into(),
                    input: serde_json::json!({}),
                    intent: None,
                    thought_signature: None,
                },
            );
            msg.duration_secs = Some(seconds);
            let badge = tool_output_token_badge(&msg.content);
            for width in [32, 120] {
                let lines = render_tool_message(&msg, width, crate::config::DiffDisplayMode::Off);
                let spans = &lines[0].spans;
                let token_index = spans
                    .iter()
                    .position(|span| span.content == badge.label)
                    .expect("missing token span");
                assert_eq!(spans[token_index].style.fg, Some(badge.color));
                assert_eq!(spans[token_index - 1].content, ", ");
                assert_eq!(spans[token_index - 2].style.fg, Some(duration_color));
                assert!(lines[0].width() < width as usize);
            }
        }
    }
}

#[test]
fn batch_subcall_colors_duration_independently_from_tokens() {
    let tool = crate::message::ToolCall {
        id: "timed-child".into(),
        name: "read".into(),
        input: serde_json::json!({}),
        intent: None,
        thought_signature: None,
    };
    for (timing, color) in [
        ("420ms", rgb(118, 118, 118)),
        ("10s", rgb(214, 184, 92)),
        ("1m", rgb(224, 118, 118)),
    ] {
        let content = format!("[tool timing: duration={timing}] {}", "x".repeat(48_000));
        let line = crate::tui::ui::tools_ui::render_batch_subcall_line(
            &tool,
            "✓",
            rgb(100, 180, 100),
            50,
            Some(60),
            Some(&content),
        );
        let duration = line
            .spans
            .iter()
            .find(|span| span.content == timing)
            .expect("missing duration span");
        assert_eq!(duration.style.fg, Some(color));
        let tokens = line
            .spans
            .iter()
            .find(|span| span.content.ends_with(" tok"))
            .expect("missing token span");
        assert_eq!(tokens.style.fg, Some(rgb(224, 118, 118)));
        assert!(line.width() <= 60);
    }
}

#[test]
fn render_tool_message_colors_high_token_badge() {
    let msg = DisplayMessage {
        role: "tool".to_string(),
        content: "x".repeat(48_000),
        tool_calls: Vec::new(),
        duration_secs: None,
        title: None,
        tool_data: Some(crate::message::ToolCall {
            id: "call_3".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file_path": "src/main.rs"}),
            intent: None,
            thought_signature: None,
        }),
    };

    let lines = render_tool_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let badge_span = lines[0]
        .spans
        .iter()
        .find(|span| span.content.contains("12k tok"))
        .expect("missing token badge");

    assert_eq!(badge_span.style.fg, Some(rgb(224, 118, 118)));
}
