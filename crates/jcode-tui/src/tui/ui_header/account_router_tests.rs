// Purpose: Check that inventory snapshots are shared and provide the login and usage fixtures.
// Invariants: Fixtures use example accounts only.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/quota_rows.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/usage_status.rs
// └── crates/jcode-tui/src/tui/ui_header/provider_label.rs
use super::*;
use crate::auth::{ActiveCredential, ProviderAuth};
use chrono::{TimeDelta, Utc};

#[path = "account_router_tests/quota_rows.rs"]
mod quota_rows;

#[path = "account_router_tests/router_inventory.rs"]
mod router_inventory;

#[path = "account_router_tests/usage_status.rs"]
mod usage_status;

fn text(lines: Vec<Line<'static>>) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Keep fixtures midway between minute boundaries while the renderer reads its clock.
fn reset_after(offset: TimeDelta) -> String {
    (Utc::now() + offset + TimeDelta::seconds(30)).to_rfc3339()
}

fn auth() -> AuthStatus {
    AuthStatus {
        anthropic: ProviderAuth {
            state: AuthState::Available,
            has_oauth: true,
            oauth_state: AuthState::Available,
            has_api_key: true,
        },
        openai: AuthState::Available,
        openai_has_oauth: true,
        openai_oauth_state: AuthState::Available,
        openai_has_api_key: true,
        openrouter: AuthState::Available,
        ..Default::default()
    }
}

fn login(provider: &'static str, label: &str, email: &str) -> OAuthLogin {
    OAuthLogin {
        provider,
        label: label.into(),
        email: Some(email.into()),
        active: true,
    }
}

fn snapshot_fixture() -> Inventory {
    Inventory {
        logins: vec![login("openai", "work", "alice@example.com")],
        pool: AccountPool {
            members: vec!["openai:work".into()],
            priorities: [("openai:work".into(), 1)].into_iter().collect(),
            ..Default::default()
        },
        expired: vec![("openai", "old".into())],
        startup_limits: Vec::new(),
        antigravity: None,
        openai_key: None,
        openai_remaining_usd: None,
    }
}

#[test]
fn inventory_snapshots_share_storage_instead_of_deep_copying() {
    let mut cache = InventoryCache::default();
    assert!(cache.replace_inventory(snapshot_fixture()));
    let original = cache.snapshot();
    let mut legacy_copies = 0;
    for _ in 0..1_000 {
        let legacy = (*original).clone();
        legacy_copies += usize::from(legacy.logins.as_ptr() != original.logins.as_ptr());
        let shared = cache.snapshot();
        assert!(Arc::ptr_eq(&shared, &original));
        assert_eq!(shared.logins.as_ptr(), original.logins.as_ptr());
        assert_eq!(shared.pool.members.as_ptr(), original.pool.members.as_ptr());
        assert_eq!(shared.expired.as_ptr(), original.expired.as_ptr());
    }
    assert_eq!(legacy_copies, 1_000);
    eprintln!("inventory login-vector copies across 1000 reads: legacy={legacy_copies}, shared=0");
}

#[test]
fn inventory_snapshot_publication_preserves_exact_invalidation() {
    let mut cache = InventoryCache::default();
    assert!(!cache.replace_inventory(Inventory::default()));
    assert!(cache.replace_inventory(snapshot_fixture()));
    let original = cache.snapshot();
    assert!(!cache.replace_inventory(snapshot_fixture()));
    assert!(Arc::ptr_eq(&original, &cache.snapshot()));

    for change in 0..3 {
        let mut changed = snapshot_fixture();
        match change {
            0 => changed.logins[0].active = false,
            1 => changed.pool.members.clear(),
            _ => changed.expired.clear(),
        }
        assert!(cache.replace_inventory(changed));
        assert!(!Arc::ptr_eq(&original, &cache.snapshot()));
        assert!(cache.replace_inventory(snapshot_fixture()));
    }
    // A published update cannot mutate a snapshot already held by a frame.
    assert!(*original == snapshot_fixture());
}

#[test]
fn inventory_shared_snapshot_preserves_header_output() {
    let direct = snapshot_fixture();
    let mut cache = InventoryCache::default();
    assert!(cache.replace_inventory(snapshot_fixture()));
    let snapshot = cache.snapshot();
    let active = ActiveCredentialOverrides {
        openai: Some(ActiveCredential::OAuth),
        anthropic: Some(ActiveCredential::OAuth),
    };
    for provider in ["openai", "anthropic"] {
        for selected in [None, Some("work"), Some("other")] {
            for width in [0u16, 1, 20, 40, 80, 120] {
                let budget = usize::from(width.saturating_sub(1));
                let expected =
                    inventory_lines(&auth(), active, &direct, provider, selected, None, budget);
                let actual =
                    inventory_lines(&auth(), active, &snapshot, provider, selected, None, budget);
                assert_eq!(actual, expected);
                assert_eq!(
                    fit_header_lines(actual, width),
                    fit_header_lines(expected, width)
                );
            }
        }
    }
}
