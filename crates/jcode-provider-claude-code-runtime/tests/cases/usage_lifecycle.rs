// Purpose: Drop one session while observing another live session’s CLI quota registration.
// Invariants: Release exactly the evicted session’s usage ownership.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
//! Purpose: release evicted sessions' quota ownership while preserving other live sessions.
use super::*;

#[tokio::test]
async fn dropping_sessions_releases_only_their_own_usage_registration() {
    let fake = Fake::new();
    let instance = format!("drop-{}", uuid::Uuid::new_v4());
    let settings = ClaudeCodeSettings {
        default_instance: instance.clone(),
        instances: vec![ClaudeCodeInstance {
            id: instance.clone(),
            ..Default::default()
        }],
        ..fake.settings()
    };
    let first = ClaudeCodeProvider::with_settings(settings.clone());
    let second = ClaudeCodeProvider::with_settings(settings);
    for provider in [&first, &second] {
        let events = run_turn(provider, &[Message::user("text please")], None).await;
        assert!(errors(&events).is_empty(), "{events:?}");
    }
    let has_usage = || {
        jcode_provider_core::cli_usage::cli_account_usage()
            .iter()
            .any(|usage| usage.instance_id == instance && !usage.windows.is_empty())
    };
    assert!(has_usage());
    drop(first);
    tokio::task::yield_now().await;
    assert!(
        has_usage(),
        "evicting one session must preserve the other live login owner"
    );
    drop(second);
    tokio::time::timeout(Duration::from_secs(5), async {
        while has_usage() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("evicting the last session must release its quota report without shutdown");
}
