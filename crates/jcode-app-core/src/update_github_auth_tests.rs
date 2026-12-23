// Purpose: Check authenticated latest-release discovery against GitHub.
// Invariants: Keep the network probe ignored by default and require a nonempty tag.
// Outbound module/file tree:
// crates/jcode-app-core/src/update_github_auth_tests.rs
// └── crates/jcode-app-core/src/update.rs
use super::*;

#[test]
#[ignore = "live network test"]
fn live_fetch_latest_release_uses_auth() {
    let release = fetch_latest_release_blocking().expect("release fetch should succeed");
    assert!(!release.tag_name.is_empty());
}
