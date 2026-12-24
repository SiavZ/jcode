// Purpose: Check diff headers and expanded rows at narrow widths.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/inline_diff_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// └── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
use super::*;

#[test]
fn expanded_diff_rows_fit_narrow_widths_and_expand_tabs() {
    let parsed = ParsedDiffLine {
        kind: DiffLineKind::Del,
        prefix: "123- ".into(),
        content: "\t界\tvalue".into(),
        file_path: None,
    };
    for width in 0..60 {
        let rows = expanded_diff_row(&parsed, None, 3, width);
        assert!(
            rows.iter().all(|row| row.width() <= width),
            "{width}: {rows:?}"
        );
    }
    let rows = expanded_diff_row(&parsed, None, 3, 60);
    assert_eq!(extract_line_text(&rows[0]), "│ 123 -     界  value");
    assert_eq!(rows[0].spans[1].style.fg, Some(diff_del_color()));
    let blank = ParsedDiffLine {
        content: String::new(),
        ..parsed
    };
    assert_eq!(expanded_diff_row(&blank, None, 3, 60).len(), 1);
}

#[test]
fn collapsed_diff_keeps_tab_indentation_and_fits_narrow_rows() {
    let new_string: String = (0..14).map(|i| format!("\tv{i}\n")).collect();
    let msg = DisplayMessage {
        role: "tool".into(),
        content: "Edited Makefile".into(),
        tool_calls: Vec::new(),
        duration_secs: None,
        title: None,
        tool_data: Some(crate::message::ToolCall {
            id: "collapsed_tabs".into(),
            name: "edit".into(),
            input: serde_json::json!({
                "file_path": "Makefile",
                "old_string": "",
                "new_string": new_string,
            }),
            intent: None,
            thought_signature: None,
        }),
    };
    let lines = render_tool_message(&msg, 20, crate::config::DiffDisplayMode::Inline);
    let rows: Vec<_> = lines
        .iter()
        .filter(|line| extract_line_text(line).contains('│'))
        .collect();
    assert_eq!(rows.len(), 13, "{lines:?}");
    assert!(rows.iter().all(|row| row.width() < 20), "{rows:?}");
    assert!(extract_line_text(rows[0]).ends_with("    v0"), "{rows:?}");
    assert!(extract_line_text(rows[6]).ends_with('…'), "{rows:?}");
}

#[test]
fn inline_diff_header_compacts_directories_before_filename() {
    let path = "/home/user/project/crates/very_long_directory/src/important_file.rs";
    let line = inline_diff_header("╭─", Some((23, 4)), Some(path), 48);
    let text = extract_line_text(&line);
    assert!(text.starts_with("╭─ diff · +23 -4 · "), "{text}");
    assert!(text.ends_with("important_file.rs"), "{text}");
    assert!(text.contains('…'), "{text}");
    assert!(line.width() <= 48);
    assert!(
        line.spans
            .iter()
            .any(|span| span.content == "+23" && span.style.fg == Some(diff_add_color()))
    );
}

#[test]
fn inline_diff_headers_fit_all_cell_budgets() {
    for path in [
        "/home/user/a/very/long/path/to/source.rs",
        "C:\\Users\\user\\project\\very_long_directory\\source.rs",
        "/目录/很长的目录/另一个目录/主文件.rs",
        "/very/long/path/a_filename_too_long_for_the_remaining_space.rs",
    ] {
        for width in 0..100 {
            for (prefix, counts) in [("╭─", Some((123, 45))), ("├─", None)] {
                let line = inline_diff_header(prefix, counts, Some(path), width);
                assert!(line.width() <= width, "width={width}, line={line:?}");
                if width >= 64 {
                    assert!(extract_line_text(&line).ends_with(".rs"), "{line:?}");
                }
            }
        }
    }
}

#[test]
fn render_tool_message_compacts_every_multi_file_diff_header() {
    let first = "/home/user/project/very_long_directory/nested/first.rs";
    let second = "/home/user/project/another_very_long_directory/nested/second.rs";
    let msg = DisplayMessage {
        role: "tool".into(),
        content: "Updated 2 files".into(),
        tool_calls: Vec::new(),
        duration_secs: None,
        title: None,
        tool_data: Some(crate::message::ToolCall {
            id: "compact_multi_file_headers".into(),
            name: "apply_patch".into(),
            input: serde_json::json!({"patch_text": format!(
                "*** Begin Patch\n*** Update File: {first}\n@@\n-old\n+new\n*** Update File: {second}\n@@\n-old\n+new\n*** End Patch\n"
            )}),
            intent: None,
            thought_signature: None,
        }),
    };
    for width in [40, 72, 120] {
        for mode in [
            crate::config::DiffDisplayMode::Inline,
            crate::config::DiffDisplayMode::FullInline,
        ] {
            let lines = render_tool_message(&msg, width, mode);
            let headers: Vec<_> = lines
                .iter()
                .filter(|line| {
                    let text = extract_line_text(line);
                    text.trim_start().starts_with("╭─ diff")
                        || text.trim_start().starts_with("├─ diff")
                })
                .collect();
            assert_eq!(headers.len(), 2, "{lines:?}");
            for (header, filename) in headers.iter().zip(["first.rs", "second.rs"]) {
                assert!(header.width() <= width as usize, "{header:?}");
                assert!(extract_line_text(header).ends_with(filename), "{header:?}");
            }
        }
    }
}

#[test]
fn centered_diff_cut_at_the_block_width_is_expandable() {
    let saved = crate::tui::markdown::center_code_blocks();
    let tool = crate::message::ToolCall {
        id: "centered_diff".into(),
        name: "edit".into(),
        input: serde_json::json!({
            "file_path": "demo.txt",
            "old_string": "",
            "new_string": "x".repeat(110),
        }),
        intent: None,
        thought_signature: None,
    };
    crate::tui::markdown::set_center_code_blocks(true);
    assert!(edit_tool_inline_diff_is_expandable(&tool, "", 140));
    crate::tui::markdown::set_center_code_blocks(false);
    assert!(!edit_tool_inline_diff_is_expandable(&tool, "", 140));
    crate::tui::markdown::set_center_code_blocks(saved);
}
