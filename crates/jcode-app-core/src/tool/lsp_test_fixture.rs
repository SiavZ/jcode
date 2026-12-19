// Purpose: Create temporary plugin manifests and restore changed environment variables on drop.
// Invariants: Place the manifest under .claude-plugin and remove variables originally absent.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/lsp_test_fixture.rs
// ├── crates/jcode-base/src/env.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/lsp_test_fixture.rs
// ├── crates/jcode-app-core/src/tool/lsp.rs
// ├── crates/jcode-app-core/src/tool/lsp_special_file_tests.rs
// └── crates/jcode-app-core/src/tool/lsp_tests.rs
//! Share disposable LSP plugin fixtures and restore test environment values.
use super::*;

pub(super) struct Restore(pub(super) Vec<(&'static str, Option<std::ffi::OsString>)>);
impl Drop for Restore {
    fn drop(&mut self) {
        for (key, value) in &self.0 {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
    }
}

pub(super) fn fixture_plugin(manifest: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".claude-plugin")).unwrap();
    std::fs::write(
        dir.path().join(".claude-plugin/plugin.json"),
        manifest.to_string(),
    )
    .unwrap();
    dir
}
