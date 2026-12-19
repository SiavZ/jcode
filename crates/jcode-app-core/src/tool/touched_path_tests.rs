// Purpose: Check resolved file keys and both patch header formats in touched path reporting.
// Invariants: Keep first occurrences in order, resolve relative paths once and ignore the null device.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/touched_path_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_touched_paths.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn touched_paths_include_patch_headers_and_path_keys() {
    let ctx = mcp_test_context(std::path::Path::new("/work"));
    let input = serde_json::json!({
        "file_path": "notes.md",
        "patch_text": "*** Begin Patch\n*** Update File: docs/a.md\n@@\n-x\n+y\n*** Add File: /abs/b.txt\n+hi\n*** Update File: notes.md\n*** End Patch",
    });
    let paths: Vec<String> = Registry::touched_paths(&input, &ctx)
        .into_iter()
        .map(|(key, path)| format!("{key}:{}", path.display()))
        .collect();
    assert_eq!(
        paths,
        vec![
            "file_path:/work/notes.md",
            "patch:/work/docs/a.md",
            "patch:/abs/b.txt",
        ]
    );

    let diff = "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1 +1 @@\n-a\n+b\n--- /dev/null\n+++ b/new.md\n";
    assert_eq!(Registry::patch_paths(diff), vec!["src/x.rs", "new.md"]);
}
