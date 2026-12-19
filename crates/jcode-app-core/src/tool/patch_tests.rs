// Purpose: Verify newline preservation, stale-context rejection and preflight across multiple files.
// Invariants: Run both tool entry points and compare original bytes after rejected batches.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/patch_tests.rs
// ├── crates/jcode-app-core/src/tool/apply_patch.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/patch.rs
// ├── crates/jcode-app-core/src/tool/patch/unified.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn context(dir: &Path) -> ToolContext {
    ToolContext {
        session_id: "unified-patch-safety-test".into(),
        message_id: "m".into(),
        tool_call_id: "t".into(),
        working_dir: Some(dir.to_path_buf()),
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: super::super::ToolExecutionMode::Direct,
    }
}

fn render(diff: &str, old: &str) -> Result<String> {
    let patches = parse_patch(diff)?;
    render_patch(&patches[0], old)
}

#[tokio::test]
async fn unified_line_endings_survive_both_tool_paths() {
    for apply_patch in [false, true] {
        for eol in ["\n", "\r\n"] {
            for patch_eol in ["\n", "\r\n"] {
                for eof in [false, true] {
                    let dir = tempfile::tempdir().unwrap();
                    let file = dir.path().join("f");
                    let ending = if eof { eol } else { "" };
                    let old = format!("anchor{eol}old{ending}");
                    let expected = format!("anchor{eol}new{eol}added{ending}");
                    let marker = if eof {
                        ""
                    } else {
                        "\\ No newline at end of file\n"
                    };
                    let diff = format!("--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n anchor\n-old\n{marker}+new\n+added\n{marker}")
                            .replace('\n', patch_eol);
                    std::fs::write(&file, &old).unwrap();
                    let tool: Box<dyn Tool> = if apply_patch {
                        Box::new(super::super::apply_patch::ApplyPatchTool::new())
                    } else {
                        Box::new(PatchTool::new())
                    };
                    tool.execute(json!({"patch_text": diff}), context(dir.path()))
                        .await
                        .unwrap();
                    assert_eq!(std::fs::read(&file).unwrap(), expected.as_bytes());
                    // A repeated patch must fail rather than matching stale text.
                    assert!(
                        tool.execute(json!({"patch_text": diff}), context(dir.path()))
                            .await
                            .is_err()
                    );
                    assert_eq!(std::fs::read(&file).unwrap(), expected.as_bytes());
                }
            }
        }
    }
}

#[test]
fn unified_crlf_multiple_hunks_preserve_untouched_bytes() {
    let diff = "--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n a\n-b\n+B\n+extra\n@@ -4 +5 @@\n-d\n+D\n";
    assert_eq!(
        render(diff, "a\r\nb\r\nc\nd\r\n").unwrap(),
        "a\r\nB\r\nextra\r\nc\nD\r\n"
    );
    // A final bare CR is content, not a CRLF terminator.
    let eof = "--- a/f\n+++ b/f\n@@ -2 +2 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
    assert!(render(eof, "a\r\nold\r").is_err());
}

#[test]
fn unified_hunks_reject_offsets_even_when_context_exists_elsewhere() {
    let diff = "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n anchor\n-old\n+new\n";
    assert_eq!(render(diff, "anchor\nold\n").unwrap(), "anchor\nnew\n");
    let error = render(diff, "concurrent edit\nanchor\nold\n").unwrap_err();
    assert!(error.to_string().contains("stale coordinates"), "{error}");
    assert!(render(diff, "entirely\nunrelated\n").is_err());
}

#[test]
fn unified_hunks_reject_malformed_ranges_counts_overlap_and_unanchored_insertions() {
    for diff in [
        "--- a/f\n+++ b/f\n@@ -99 +99 @@\n-a\n+b\n",
        "--- a/f\n+++ b/f\n@@ -1,2 +1 @@\n-a\n+b\n",
        "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n-extra\n",
        "--- a/f\n+++ b/f\n@@ -0,1 +1 @@\n-a\n+b\n",
        "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n@@ -1 +1 @@\n-a\n+c\n",
        "--- a/f\n+++ b/f\n@@ -1,0 +2 @@\n+unanchored\n",
    ] {
        assert!(
            render(diff, "a\n").is_err(),
            "accepted malformed or unverifiable patch: {diff}"
        );
    }
}

#[test]
fn unified_hunks_use_original_coordinates_and_preserve_eof() {
    let diff = "--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n a\n-b\n+B\n+extra\n@@ -4 +5 @@\n-d\n+D\n";
    assert_eq!(render(diff, "a\nb\nc\nd\n").unwrap(), "a\nB\nextra\nc\nD\n");
    let eof = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
    assert_eq!(render(eof, "old").unwrap(), "new");
    assert!(render(eof, "old\n").is_err());
    // A source line beginning with -- is not another file header.
    assert_eq!(
        render("--- a/f\n+++ b/f\n@@ -1 +1 @@\n--- old\n+new\n", "-- old\n").unwrap(),
        "new\n"
    );
}

#[tokio::test]
async fn unified_apply_patch_fallback_rejects_stale_context_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    let old = "prefix\nconcurrent edit\nanchor\nold\nsuffix\n";
    std::fs::write(&file, old).unwrap();
    let diff = "--- a/f\n+++ b/f\n@@ -2,3 +2,3 @@\n anchor\n-old\n+new\n suffix\n";
    // Reproduce the incident: git accepts the context at an offset, but
    // this applier must not interpret that as a valid absolute coordinate.
    let mut git = jcode_env::command("git")
        .args(["apply", "--check", "-"])
        .current_dir(dir.path())
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(git.stdin.as_mut().unwrap(), diff.as_bytes()).unwrap();
    drop(git.stdin.take());
    let checked = git.wait_with_output().unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let error = super::super::apply_patch::ApplyPatchTool::new()
        .execute(json!({"patch_text":diff}), context(dir.path()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("context mismatch"));
    assert_eq!(std::fs::read_to_string(file).unwrap(), old);
}

#[tokio::test]
async fn unified_batch_preflights_all_files_before_creating_modifying_or_deleting() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("first"), "first\n").unwrap();
    std::fs::write(dir.path().join("delete"), "keep me\n").unwrap();
    std::fs::write(dir.path().join("last"), "concurrent last\n").unwrap();
    let diff = "--- a/first\n+++ b/first\n@@ -1 +1 @@\n-first\n+changed\n--- /dev/null\n+++ b/new/created\n@@ -0,0 +1 @@\n+created\n--- a/delete\n+++ /dev/null\n@@ -1 +0,0 @@\n-keep me\n--- a/last\n+++ b/last\n@@ -1 +1 @@\n-wrong\n+bad\n";
    assert!(
        PatchTool::new()
            .execute(json!({"patch_text":diff}), context(dir.path()))
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("first")).unwrap(),
        "first\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("delete")).unwrap(),
        "keep me\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("last")).unwrap(),
        "concurrent last\n"
    );
    assert!(
        !dir.path().join("new").exists(),
        "preflight must not even create parent directories"
    );
}

#[tokio::test]
async fn unified_later_hunk_failure_and_delete_mismatch_leave_original_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, "a\nb\n").unwrap();
    for diff in [
        "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+A\n@@ -2 +2 @@\n-missing\n+B\n",
        "--- a/f\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-missing\n",
    ] {
        assert!(
            PatchTool::new()
                .execute(json!({"patch_text":diff}), context(dir.path()))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\nb\n");
    }
}

#[tokio::test]
async fn unified_verified_batch_applies_creation_modification_and_deletion() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), "old\n").unwrap();
    std::fs::write(dir.path().join("delete"), "gone\n").unwrap();
    let diff = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n--- /dev/null\n+++ b/created\n@@ -0,0 +1 @@\n+created\n--- a/delete\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
    PatchTool::new()
        .execute(json!({"patch_text":diff}), context(dir.path()))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f")).unwrap(),
        "new\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("created")).unwrap(),
        "created\n"
    );
    assert!(!dir.path().join("delete").exists());
}
