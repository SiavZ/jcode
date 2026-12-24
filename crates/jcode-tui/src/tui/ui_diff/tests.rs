// Purpose: Check diff parsing, line numbers, file boundaries and change counts.
// Invariants: Cover numbered, raw and generated diffs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diff/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// └── crates/jcode-tui/src/tui/ui_diff/change_counts.rs
use super::{
    DiffLineKind, collect_diff_lines, diff_change_counts_for_tool,
    diff_counts_from_apply_patch_input, generate_diff_lines_from_strings,
};
use crate::message::ToolCall;
use serde_json::json;

#[test]
fn numbered_diff_consumes_only_the_format_separator() {
    for (raw, prefix, expected) in [
        ("42+     nested();  ", "42+ ", "    nested();  "),
        ("  7- \t\told();\t", "7- ", "\t\told();\t"),
        ("1+ ", "1+ ", ""),
        ("2-    ", "2- ", "   "),
        ("3+ \t", "3+ ", "\t"),
    ] {
        let line = super::parse_diff_line(raw).unwrap();
        assert_eq!(line.prefix, prefix, "{raw:?}");
        assert_eq!(line.content, expected, "{raw:?}");
    }
}

#[test]
fn raw_diff_preserves_every_character_after_the_sign() {
    for (raw, expected) in [
        ("+    nested();  ", "    nested();  "),
        ("-\t\told();\t", "\t\told();\t"),
        ("+ 42+ source", " 42+ source"),
        ("-1- source", "1- source"),
        ("+", ""),
        ("-", ""),
        ("+   ", "   "),
        ("-\t", "\t"),
    ] {
        let line = super::parse_diff_line(raw).unwrap();
        assert_eq!(line.content, expected, "{raw:?}");
        assert_eq!(line.prefix, &raw[..1]);
        assert_eq!(
            line.kind,
            if raw.starts_with('+') {
                DiffLineKind::Add
            } else {
                DiffLineKind::Del
            }
        );
    }
    assert!(super::parse_diff_line("  +context").is_none());
    assert!(super::parse_diff_line("42+missing separator").is_none());
}

#[test]
fn generated_diff_retains_indentation_trailing_space_and_blank_lines() {
    let lines =
        generate_diff_lines_from_strings("", "    nested();  \r\n\t\tchild();\n\n \t\nlast  ");
    let contents: Vec<_> = lines.iter().map(|line| line.content.as_str()).collect();
    assert_eq!(
        contents,
        ["    nested();  ", "\t\tchild();", "", " \t", "last  "]
    );
    assert_eq!(lines[2].prefix, "3+ ");
    assert_eq!(lines[4].prefix, "5+ ");
    let removed = generate_diff_lines_from_strings("\n\t\n", "");
    assert_eq!(removed.len(), 2);
    assert_eq!(removed[0].kind, DiffLineKind::Del);
    assert_eq!(removed[0].content, "");
    assert_eq!(removed[1].content, "\t");
}

#[test]
fn apply_patch_counts_ignore_context_lines_with_plus_or_minus_prefixes() {
    let input = json!({
        "patch_text": "*** Begin Patch\n*** Update File: demo.txt\n@@\n  +context line\n  -context line\n+added line\n-deleted line\n*** End Patch\n"
    });

    assert_eq!(diff_counts_from_apply_patch_input(&input), Some((1, 1)));
}

#[test]
fn collected_apply_patch_lines_retain_file_boundaries() {
    let patch = "*** Begin Patch\n*** Update File: a.txt\n@@\n-old a\n+new a\n*** Update File: b.txt\n@@\n-old b\n+new b\n*** End Patch\n";

    let lines = collect_diff_lines(patch);

    assert_eq!(lines.len(), 4);
    assert!(
        lines[..2]
            .iter()
            .all(|line| line.file_path.as_deref() == Some("a.txt"))
    );
    assert!(
        lines[2..]
            .iter()
            .all(|line| line.file_path.as_deref() == Some("b.txt"))
    );
}

#[test]
fn changed_lines_that_look_like_file_headers_stay_changes() {
    let unified = "--- a/a.sql\n+++ b/a.sql\n@@ -1,2 +1,2 @@\n--- old note\n+++ counter\n same\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-old\n+new\n";
    let envelope = "*** Begin Patch\n*** Update File: a.sql\n@@\n--- old note\n+++ counter\n same\n*** Update File: b.txt\n@@\n-old\n+new\n*** End Patch\n";
    for patch in [unified, envelope] {
        let lines = collect_diff_lines(patch);
        let seen: Vec<_> = lines
            .iter()
            .map(|line| (line.file_path.as_deref(), line.content.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (Some("a.sql"), "-- old note"),
                (Some("a.sql"), "++ counter"),
                (Some("b.txt"), "old"),
                (Some("b.txt"), "new"),
            ],
            "{patch}"
        );
    }
    let tool = ToolCall {
        name: "patch".to_string(),
        input: json!({ "patch_text": unified }),
        ..Default::default()
    };
    assert_eq!(diff_change_counts_for_tool(&tool, ""), (2, 2));
}

#[test]
fn write_tool_falls_back_to_content_diff_counts() {
    let tool = ToolCall {
        id: "tool_1".to_string(),
        name: "write".to_string(),
        input: json!({
            "file_path": "demo.txt",
            "content": "first line\nsecond line\n"
        }),
        intent: None,
        thought_signature: None,
    };

    assert_eq!(diff_change_counts_for_tool(&tool, ""), (2, 0));
}

#[test]
fn multiedit_pascal_case_falls_back_to_input_diff_counts() {
    let tool = ToolCall {
        id: "tool_2".to_string(),
        name: "MultiEdit".to_string(),
        input: json!({
            "file_path": "demo.txt",
            "edits": [
                {"old_string": "two\n", "new_string": "TWO\n"},
                {"old_string": "three\n", "new_string": "THREE\n"}
            ]
        }),
        intent: None,
        thought_signature: None,
    };

    assert_eq!(diff_change_counts_for_tool(&tool, ""), (2, 2));
}

#[test]
fn generated_diff_lines_use_old_and_new_line_numbers() {
    let lines = generate_diff_lines_from_strings("one\ntwo\nthree\n", "one\nthree\nfour\nfive\n");

    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].kind, DiffLineKind::Del);
    assert_eq!(lines[0].prefix, "2- ");
    assert_eq!(lines[1].kind, DiffLineKind::Add);
    assert_eq!(lines[1].prefix, "3+ ");
    assert_eq!(lines[2].kind, DiffLineKind::Add);
    assert_eq!(lines[2].prefix, "4+ ");
}

#[test]
fn collect_diff_lines_does_not_duplicate_attached_file_diff_when_numbered_summary_present() {
    let content = "\
Edited tools/ship-toolchain.py: replaced 1 occurrence(s)
549- remote_root = capture(
549+ remote_root = subprocess.check_output(
556+ text=True,

File diff:
```diff
--- a/tools/ship-toolchain.py
+++ b/tools/ship-toolchain.py
@@ -546,6 +546,7 @@
-    remote_root = capture(
+    remote_root = subprocess.check_output(
+        text=True,
```
";

    let lines = collect_diff_lines(content);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].prefix, "549- ");
    assert_eq!(lines[1].prefix, "549+ ");
    assert_eq!(lines[2].prefix, "556+ ");
}

#[test]
fn collect_diff_lines_uses_attached_file_diff_when_primary_has_no_diff_lines() {
    let content = "\
Successfully wrote 2 lines to demo.txt

File diff:
```diff
--- /dev/null
+++ b/demo.txt
@@ -0,0 +1,2 @@
+hello
+world
```
";

    let lines = collect_diff_lines(content);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].kind, DiffLineKind::Add);
    assert_eq!(lines[0].content, "hello");
    assert_eq!(lines[0].file_path.as_deref(), Some("demo.txt"));
    assert_eq!(lines[1].kind, DiffLineKind::Add);
    assert_eq!(lines[1].content, "world");
}
