// Purpose: Check reload, file activity and login notices.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/system_row_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// └── crates/jcode-tui/src/tui/ui_messages/tests.rs
use super::*;

#[test]
fn oauth_login_progress_renderer_keeps_short_link_and_hides_full_details() {
    let url =
        "https://example.invalid/authorize?state=private-state&code_challenge=private-challenge";
    let summary = format!(
        "✓ Sign-in link ready\n◌ Waiting for browser approval\n[Open OpenAI sign-in]({url})\nPaste callback URL here · /cancel"
    );
    let mut msg = DisplayMessage::system(jcode_tui_messages::encode_collapsible_swarm_content(
        "Sign-in details",
        &format!(
            "{summary}\n\n<!-- oauth-details -->\n\nFull sign-in URL:\n{url}\n\nManual fallback details"
        ),
    ));
    msg.title = Some("OpenAI login".to_string());
    for width in [40, 80, 120] {
        let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
        let text = lines
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Sign-in link ready"));
        assert!(text.contains("Waiting for browser approval"));
        assert!(text.contains("Open OpenAI sign-in"));
        assert!(text.contains(SWARM_EXPAND_BADGE));
        assert!(!text.contains("private-state"));
        assert!(!text.contains("Manual fallback details"));
        assert!(lines.iter().all(|line| line.width() <= width as usize));
    }
    msg.content = jcode_tui_messages::toggle_collapsible_swarm_content(&msg.content).unwrap();
    let lines = render_system_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let text = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("private-state"));
    assert!(text.contains("Manual fallback details"));
    assert!(text.contains(SWARM_COLLAPSE_BADGE));
}

#[test]
fn successful_reload_notice_hides_internal_directive() {
    for content in [
        "[auto] Reload succeeded (old → new-dirty). Continue immediately from where you left off.",
        "[auto] Reload complete. Resuming your task.\n\nContinue the user's latest request.\nBuild: old → new.",
        "Reload complete. Resuming your task.\nBuild: old → new.",
    ] {
        let msg = DisplayMessage::system(content);
        for width in [1, 10, 30, 80, 120] {
            let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].width() <= width as usize);
            if width >= 80 {
                let text = extract_line_text(&lines[0]);
                let expected = if content.contains("Build: ") {
                    "Reload complete. Resuming your task. Build old → new"
                } else {
                    "Reload complete. Resuming your task."
                };
                assert_eq!(text.trim(), expected);
            }
        }
        assert_eq!(msg.content, content);
    }
}

#[test]
fn transient_system_notices_are_single_line_without_changing_content() {
    let notices = [
        "[auto] Your session was interrupted by a server reload while a tool was running. The\ntool was aborted and results may be incomplete. Continue exactly where you left off.",
        "Reload complete - continuing because a recovery directive was pending.",
        "Stream read timeout: no data received for 180 seconds",
        "📡 Network appears offline - waiting to retry automatically. listening for Linux\nnetlink changes via `ip monitor`; also verifying with reconnect probes",
        "✓ Retrying continuation... (system message)",
        "An ordinary status notice that should never wrap even in a narrow terminal.",
        "[auto] Continue the task.\nKeep the todo up to date.",
    ];
    for content in notices {
        let msg = DisplayMessage::system(content);
        for width in [1, 10, 30, 80, 120] {
            let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
            assert_eq!(lines.len(), 1, "{content:?} at width {width}");
            assert!(lines[0].width() <= width as usize);
            assert!(!extract_line_text(&lines[0]).contains('\n'));
        }
        assert_eq!(
            msg.content, content,
            "display must not rewrite agent instructions"
        );
    }
    let msg = DisplayMessage::system(notices[0]);
    let lines = render_system_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    assert_eq!(
        extract_line_text(&lines[0]).trim(),
        "Server reloaded; resuming interrupted work."
    );
}

#[test]
fn ordinary_multiline_and_markdown_notices_are_one_terminal_row() {
    let saved = markdown::center_code_blocks();
    for centered in [false, true] {
        markdown::set_center_code_blocks(centered);
        for content in [
            "Header line\n  indented detail\n\nNext block",
            "**Status updated**\n- 工作账户 e\u{301} reconnected\n- More detail that must not wrap",
            "Using `some/very/long/path.rs` with **formatting** and a long status message",
            "\u{1b}[35mUpdated\u{1b}[0m\n\tMore details",
        ] {
            let msg = DisplayMessage::system(content);
            for width in 0..=120 {
                let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
                assert_eq!(
                    lines.len(),
                    usize::from(width != 0),
                    "{content:?} at {width}"
                );
                for line in &lines {
                    assert!(line.width() <= width as usize, "{line:?} at {width}");
                    assert!(!extract_line_text(line).contains(['\n', '\t', '\u{1b}']));
                }
                assert_eq!(
                    msg.content, content,
                    "display must not rewrite stored content"
                );
            }
        }
    }
    markdown::set_center_code_blocks(saved);
}

#[test]
fn file_activity_is_neutral_and_one_row_including_legacy_titles() {
    let saved = markdown::center_code_blocks();
    let content = jcode_tui_messages::encode_collapsible_swarm_content(
        "…/src/工作账户/e\u{301}.rs · Edited lines 323-348 (1 occurrence)",
        "Intent: fix the parser\n\n```text\n323- old line\n323+ new line\n```",
    );
    for centered in [false, true] {
        markdown::set_center_code_blocks(centered);
        for title in ["File activity · moss", "File activity"] {
            let msg = DisplayMessage::swarm(title, &content);
            for width in 0..=120 {
                let lines = render_swarm_message(&msg, width, crate::config::DiffDisplayMode::Off);
                assert_eq!(lines.len(), usize::from(width != 0), "{title} at {width}");
                for line in &lines {
                    assert!(line.width() <= width as usize, "{line:?} at {width}");
                    let text = extract_line_text(line);
                    assert!(!text.contains("Intent:"));
                    assert!(!text.contains("old line"));
                    for span in &line.spans {
                        if !span.content.trim().is_empty() {
                            assert_eq!(span.style.fg, Some(dim_color()), "{span:?}");
                        }
                    }
                    if width >= 80 {
                        assert!(text.contains(SWARM_DIFF_EXPAND_BADGE));
                        assert!(text.trim_end().ends_with(SWARM_DIFF_EXPAND_BADGE));
                    }
                }
            }
        }
    }
    markdown::set_center_code_blocks(saved);
}

#[test]
fn file_activity_explicit_expansion_preserves_diff_details() {
    let content = jcode_tui_messages::encode_collapsible_swarm_content(
        "src/parser.rs · Edited lines 323-348",
        "Intent: fix the parser\n\n```text\n323- old line\n323+ new line\n```",
    );
    let expanded = jcode_tui_messages::toggle_collapsible_swarm_content(&content).unwrap();
    let msg = DisplayMessage::swarm("File activity · moss", expanded);
    let lines = render_swarm_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let text = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(lines.len() > 1);
    assert!(text.contains(SWARM_DIFF_COLLAPSE_BADGE));
    assert!(text.contains("Intent: fix the parser"));
    assert!(text.contains("323- old line"));
    assert!(text.contains("323+ new line"));
}

#[test]
fn raw_file_activity_system_notice_is_neutral_without_rewriting_content() {
    let content = "⚠️ File activity: /home/jeremy/jcode/src/parser.rs - moss previously read this file: read lines 1-1000\nMore details";
    let msg = DisplayMessage::system(content);
    let lines = render_system_message(&msg, 60, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].width() <= 60);
    assert!(
        lines[0]
            .spans
            .iter()
            .all(|span| span.style.fg == Some(dim_color()))
    );
    assert_eq!(msg.content, content);
}

#[test]
fn interactive_login_prompt_keeps_instructions_visible() {
    let msg = DisplayMessage::system(
        "Azure OpenAI Login\n\nEnter your endpoint below.\nType /cancel to abort.",
    );
    let lines = render_system_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let text = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(lines.len() > 1);
    assert!(text.contains("Enter your endpoint below."));
    assert!(text.contains("/cancel"));
}
