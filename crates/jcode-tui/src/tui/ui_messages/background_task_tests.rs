// Purpose: Check background task results, failures and progress.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/background_task_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// └── crates/jcode-tui/src/tui/ui_messages/tests.rs
use super::*;

#[test]
fn render_background_task_failure_is_compact() {
    let called = (chrono::Utc::now() - chrono::Duration::seconds(125)).to_rfc3339();
    let msg = DisplayMessage::background_task(format!(
        "**Background task** `bg123` · `Comparison trace` (`bash`) · ✗ failed · 11.0s · exit 101\n\n_Called at:_ `{called}`\n\n```text\n[stderr] justrust: remote build\n[stderr] warning: unused variable\n[stderr] error[E0308]: mismatched types\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`"
    ));
    let lines = render_background_task_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 2);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plain.contains("✗ bash · Comparison trace · 2m ago"),
        "{plain}"
    );
    assert!(
        plain.contains("╰─exit 101 · [E0308]: mismatched types"),
        "{plain}"
    );
    assert!(!plain.contains("remote build"));
    assert_eq!(
        extract_line_text(&lines[1]).find('╰').unwrap(),
        extract_line_text(&lines[0]).find('✗').unwrap()
    );
    assert!(
        lines[0]
            .spans
            .iter()
            .any(|span| span.content == "bash" && span.style.fg == Some(tool_color()))
    );
    assert!(
        lines[0]
            .spans
            .iter()
            .any(|span| span.content.contains('✗') && span.style.fg == Some(rgb(220, 100, 100)))
    );
    assert!(
        lines[1]
            .spans
            .iter()
            .all(|span| span.content.trim().is_empty() || span.style.fg == Some(dim_color()))
    );
    assert!(
        msg.content
            .contains("bg action=\"output\" task_id=\"bg123\"")
    );
    for width in [0, 1, 2, 8, 20, 40] {
        let lines =
            render_background_task_message(&msg, width, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 2);
        for line in lines {
            assert!(UnicodeWidthStr::width(extract_line_text(&line).as_str()) <= width as usize);
        }
    }
}

#[test]
fn render_background_task_failure_without_diagnostic_is_honest() {
    let msg = DisplayMessage::background_task(
        "**Background task** `bg123` · `bash` · ✗ failed · 7.1s · exit 1\n\n_No output captured._\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`",
    );
    let plain = render_background_task_message(&msg, 100, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plain.contains("✗ bash · took 7.1s"), "{plain}");
    assert!(plain.contains("╰─exit 1 · no diagnostic captured"));
}

#[test]
fn selfdev_build_status_uses_one_tool_row() {
    for (status, label) in [
        ("running", "◌ selfdev build · running"),
        ("↻ superseded", "↻ selfdev build · superseded"),
    ] {
        let msg = DisplayMessage::background_task(format!(
            "**Background task** `bg123` · `selfdev-build` · {status} · 84.0s · exit 0\n\n```text\ncompiler output\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`"
        ));
        for width in [20, 80] {
            let lines =
                render_background_task_message(&msg, width, crate::config::DiffDisplayMode::Off);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].width() <= width as usize);
            if width == 80 {
                assert!(lines[0].to_string().contains(label));
            }
        }
    }
}

#[test]
fn render_background_task_success_is_compact_and_preserves_raw_output() {
    let msg = DisplayMessage::background_task(
        "**Background task** `bg123` · `bash` · ✓ completed · 7.1s · exit 0\n\n```text\nline 1\nline 2\nline 3\nline 4\nline 5\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`",
    );

    let lines = render_background_task_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(lines.len(), 1);
    assert!(plain.contains("✓ bash · took 7.1s"), "{plain}");
    assert!(!plain.contains("exit 0"));
    assert!(!plain.contains("line 1"));
    assert!(!plain.contains("more line"));
    assert!(!plain.contains('╭') && !plain.contains('│') && !plain.contains('╰'));
    assert!(
        lines[0].spans.iter().any(|span| {
            span.content.contains('✓') && span.style.fg == Some(rgb(120, 210, 140))
        })
    );
    assert!(
        lines[0]
            .spans
            .iter()
            .any(|span| { span.content == "bash" && span.style.fg == Some(tool_color()) })
    );
    assert!(msg.content.contains("line 5"));
    assert!(
        msg.content
            .contains("bg action=\"output\" task_id=\"bg123\"")
    );
    assert!(!plain.contains("task bg123 · bash"));
    assert!(!plain.contains("Preview"));
    assert!(!plain.contains("Full output"));
    assert!(!plain.contains("bg action=\"output\" task_id=\"bg123\""));
}

#[test]
fn render_background_task_success_hides_ansi_preview_without_changing_raw() {
    let msg = DisplayMessage::background_task(
        "**Background task** `bg123` · `bash` · ✓ completed · 0.1s · exit 0\n\n```text\n\u{1b}[32m✓\u{1b}[39m passes \u{1b}[2m12ms\u{1b}[22m\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`",
    );

    let raw = msg.content.clone();
    let plain = render_background_task_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("✓ bash · took 0.1s"), "{plain}");
    assert!(!plain.contains("passes"));
    assert_eq!(msg.content, raw);
    assert!(!plain.contains('\u{1b}'));
    assert!(!plain.contains("[32m"));
    assert!(!plain.contains("[2m"));
}

#[test]
fn render_background_task_success_fits_unicode_and_narrow_widths() {
    let raw = "**Background task** `bg-unicode` · `验证界面 e\u{301} 🦀 long background intent` (`bash`) · ✓ completed · 12.3s · exit 0\n\n```text\nlarge output must stay hidden\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg-unicode\"`";
    let msg = DisplayMessage::background_task(raw);
    for width in [0, 1, 2, 3, 8, 16, 20, 40, 100] {
        let lines =
            render_background_task_message(&msg, width, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 1);
        let text = extract_line_text(&lines[0]);
        assert!(
            UnicodeWidthStr::width(text.as_str()) <= width as usize,
            "width={width}: {text}"
        );
        assert!(!text.contains("large output"));
        if width >= 40 {
            assert!(text.contains("took 12.3s"), "{text}");
        }
        if width == 100 {
            assert!(
                text.contains("✓ bash · 验证界面 e\u{301} 🦀 long background intent"),
                "{text}"
            );
        }
    }
    assert_eq!(msg.content, raw);
}

#[test]
fn render_system_message_strips_ansi_from_existing_inline_command_preview() {
    let msg = DisplayMessage::system(
        "Shell command · ✓ exit 0 · 12ms\n\n  cargo test\n\n  \u{1b}[32m✓\u{1b}[39m passes \u{1b}[2m12ms\u{1b}[22m",
    );

    let plain = render_system_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        plain.contains("✓ passes 12ms"),
        "rendered preview:\n{plain}"
    );
    assert!(!plain.contains('\u{1b}'));
    assert!(!plain.contains("[32m"));
    assert!(!plain.contains("[2m"));
}

#[test]
fn render_background_task_message_uses_swarm_flavor_for_swarm_tool() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::background_task(
        "**Background task** `bg777` · `run_plan (6 nodes, deep mode)` (`swarm`) · ✓ completed · 92.4s · exit 0\n\n```text\nSwarm plan reached terminal/blocked state after 9 loop(s). completed=6 blocked=0 cycles=0 active=0 assignments=8\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"bg777\"`",
    );

    let lines = render_background_task_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(plain, "🐝 ✓ run plan · 92.4s");
    assert!(!plain.contains("bg777"));
    assert!(!plain.contains("Swarm plan reached terminal/blocked state"));
}

#[test]
fn render_background_task_progress_message_uses_swarm_flavor_for_swarm_tool() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::background_task(
        "**Background task progress** `bg777` · `run_plan (6 nodes, deep mode)` (`swarm`)\n\n[####--------] 33% · 2/6 nodes · completed 2 · blocked 0 · active 3 · assignments 5 (reported)",
    );

    let lines = render_background_task_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(plain, "🐝 ● run plan · 2/6");
    assert!(!plain.contains("bg777"));
}

#[test]
fn render_background_task_progress_message_uses_box_with_progress_bar() {
    let msg = DisplayMessage::background_task(
        "**Background task progress** `bg123` · `bash`\n\n[#####-------] 42% · Running tests (reported)",
    );

    let lines = render_background_task_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("◌ bg bash · bg123"));
    assert!(plain.contains("█"));
    assert!(plain.contains("░"));
    assert!(plain.contains("42%"));
    assert!(plain.contains("Running tests"));
    assert!(plain.contains("Latest status: bg action=\"status\" task_id=\"bg123\""));
    assert_eq!(
        plain.matches('│').count(),
        4,
        "expected compact progress row plus status hint:\n{plain}"
    );
    assert!(!plain.contains("Latest update"));
    assert!(!plain.contains("Source: reported"));
    assert!(!plain.contains("**Background task progress**"));
}

#[test]
fn render_background_task_messages_prefer_display_name() {
    let completion = DisplayMessage::background_task(
        "**Background task** `bg123` · `Run integration tests` (`bash`) · ✓ completed · 7.1s · exit 0\n\n_No output captured._\n\n_Full output:_ `bg action=\"output\" task_id=\"bg123\"`",
    );
    let completion_plain =
        render_background_task_message(&completion, 100, crate::config::DiffDisplayMode::Off)
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
    assert!(completion_plain.contains("✓ bash · Run integration tests · took 7.1s"));

    let progress = DisplayMessage::background_task(
        "**Background task progress** `bg123` · `Run integration tests` (`bash`)\n\n[#####-------] 42% · Running tests (reported)",
    );
    let progress_plain =
        render_background_task_message(&progress, 100, crate::config::DiffDisplayMode::Off)
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
    assert!(progress_plain.contains("◌ bg Run integration tests · bg123"));
}
