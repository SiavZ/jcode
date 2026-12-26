// Purpose: Check legacy pool decoding, tier order, manual membership, route promotion and rotation.
// Invariants: A priority edit cannot enroll a manual key and reordering visible accounts must preserve hidden entries.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pool/tests.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_pool/routes.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::routes::model_for_route;
use super::*;

#[test]
fn subscription_tiers_are_conservative_and_overridable() {
    for plan in ["pro", "promax", " Pro "] {
        assert_eq!(subscription_priority("openai:a", Some(plan)), 0);
    }
    assert_eq!(subscription_priority("claude:a", Some("max")), 0);
    for plan in [None, Some("plus"), Some("team"), Some("future-plan")] {
        assert_eq!(subscription_priority("openai:a", plan), 1);
    }
    assert_eq!(subscription_priority("openai:a", Some("free")), 2);
    assert_eq!(subscription_priority("openai-api", Some("pro")), 2);
    let mut pool = AccountPool::default();
    pool.set_priority("openai-api", 0);
    assert_eq!(pool.priority("openai-api"), 0);
    pool.clear_priority("openai-api");
    assert_eq!(pool.priority("openai-api"), 2);
    assert!(!default_member("antigravity", false));
}

#[test]
fn legacy_pool_loads_without_priorities_and_overrides_roundtrip() {
    let mut pool: AccountPool =
        serde_json::from_str(r#"{"members":["openai-api"],"excluded":["antigravity"]}"#).unwrap();
    assert!(pool.priorities.is_empty());
    pool.set_priority("openai-api", 7);
    let saved = serde_json::to_string(&pool).unwrap();
    assert_eq!(serde_json::from_str::<AccountPool>(&saved).unwrap(), pool);
}

#[test]
fn priority_tiers_precede_order_and_never_enroll_manual_accounts() {
    let mut pool = AccountPool {
        members: vec![
            "openai-api".into(),
            "work".into(),
            "personal".into(),
            "claude".into(),
        ],
        ..Default::default()
    };
    for (key, priority) in [
        ("openai-api", 2),
        ("work", 1),
        ("personal", 0),
        ("claude", 0),
        ("manual", 0),
    ] {
        pool.set_priority(key, priority);
    }
    let list = accounts(&[
        ("openai-api", false),
        ("work", true),
        ("personal", true),
        ("claude", true),
        ("manual", false),
    ]);
    assert_eq!(
        pool.partition(&list),
        (
            vec!["personal", "claude", "work", "openai-api"],
            vec!["manual"]
        )
    );
    pool.excluded.push("personal".into());
    assert!(!pool.is_member("personal", true));
    assert_eq!(pool.partition(&list).0, ["claude", "work", "openai-api"]);
}

#[test]
fn rotation_stays_with_highest_available_tier_before_lower_tiers() {
    let mut pool = AccountPool {
        members: vec!["openai:a".into(), "openai:work".into(), "openai:b".into()],
        ..Default::default()
    };
    pool.set_priority("openai:a", 0);
    pool.set_priority("openai:b", 0);
    pool.set_priority("openai:work", 1);
    let labels = ["a", "work", "b"].map(str::to_owned);
    assert_eq!(pool.rotation("openai", Some("a"), &labels), ["b", "work"]);
    assert_eq!(pool.rotation("openai", Some("work"), &labels), ["a", "b"]);
}

fn accounts(entries: &[(&str, bool)]) -> Vec<(String, bool)> {
    entries
        .iter()
        .map(|(key, default)| (key.to_string(), *default))
        .collect()
}

#[test]
fn account_keys_map_to_distinct_default_routes() {
    assert_eq!(
        default_route_for_key("claude:claude-otter"),
        Some("claude-oauth")
    );
    assert_eq!(
        default_route_for_key("anthropic-api"),
        Some("anthropic-api")
    );
    assert_eq!(
        default_route_for_key("openai:openai-otter"),
        Some("openai-oauth")
    );
    assert_eq!(default_route_for_key("openai-api"), Some("openai-api"));
    assert_eq!(default_route_for_key("openrouter"), Some("openrouter"));
    assert_eq!(default_route_for_key("no-such-provider"), None);
}

#[test]
fn default_model_follows_same_vendor_routes_only() {
    assert_eq!(
        model_for_route(Some("anthropic-api:claude-opus-5-5"), "claude-oauth").as_deref(),
        Some("claude-oauth:claude-opus-5-5")
    );
    assert_eq!(
        model_for_route(Some("claude-opus-5-5"), "anthropic-api").as_deref(),
        Some("anthropic-api:claude-opus-5-5")
    );
    assert_eq!(
        model_for_route(Some("anthropic-api:claude-opus-5-5"), "openai-oauth"),
        None
    );
    assert_eq!(
        model_for_route(Some("openai-api:gpt-5.5"), "openai-oauth").as_deref(),
        Some("openai-oauth:gpt-5.5")
    );
    assert_eq!(model_for_route(None, "openai-api"), None);
}

#[test]
fn jcode_subscription_joins_by_default_but_comes_last() {
    // It reads the account store, which refills the shared usage index.
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    assert!(default_member("jcode", true));
    assert!(default_member("claude:claude-otter", false));
    assert!(!default_member("openai-api", true));
    let pool = AccountPool::default();
    let list = accounts(&[
        ("jcode", default_member("jcode", true)),
        ("claude:claude-otter", true),
        ("openai-api", default_member("openai-api", true)),
        ("copilot", true),
    ]);
    let (members, others) = pool.partition(&list);
    assert_eq!(members, ["claude:claude-otter", "copilot", "jcode"]);
    assert_eq!(others, ["openai-api"]);
    // Once the user places it, their order wins.
    let pool = AccountPool {
        members: vec!["jcode".into(), "claude:claude-otter".into()],
        excluded: vec![],
        ..Default::default()
    };
    assert_eq!(pool.partition(&list).0[0], "jcode");
}

#[test]
fn default_route_changes_elsewhere_reorder_the_pool() {
    let active = |provider: &str| match provider {
        "claude" => Some("claude-fox".to_string()),
        "openai" => Some("openai-otter".to_string()),
        _ => None,
    };
    let mut pool = AccountPool {
        members: vec![
            "claude:claude-otter".into(),
            "claude:claude-fox".into(),
            "openai:openai-otter".into(),
            "anthropic-api".into(),
        ],
        excluded: vec!["openai-api".into()],
        ..Default::default()
    };
    // The model picker's `anthropic-api` route moves the API key to #1.
    assert!(pool.promote_route("anthropic-api", active));
    assert_eq!(pool.members[0], "anthropic-api");
    // `claude` and `claude-oauth` are the same route: the active login wins.
    assert!(pool.promote_route("claude", active));
    assert_eq!(pool.members[0], "claude:claude-fox");
    assert!(!pool.promote_route("claude-oauth", active));
    // A manual API key stays manual even when chosen as the default.
    assert!(!pool.promote_route("openai-api", active));
    assert!(!pool.members.contains(&"openai-api".to_string()));
    assert!(same_route("claude", "claude-oauth"));
    assert!(!same_route("claude-oauth", "anthropic-api"));
}

#[test]
fn defaults_put_subscriptions_in_and_api_keys_out() {
    // It reads the account store, which refills the shared usage index.
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let pool = AccountPool::default();
    let list = accounts(&[
        ("openai:openai-otter", true),
        ("openai-api", false),
        ("claude:claude-otter", true),
    ]);
    let (members, others) = pool.partition(&list);
    assert_eq!(members, ["openai:openai-otter", "claude:claude-otter"]);
    assert_eq!(others, ["openai-api"]);
}

#[test]
fn placing_moves_between_groups_and_preserves_order() {
    let mut pool = AccountPool::default();
    let list = accounts(&[("a", true), ("b", true), ("key", false)]);
    let (visible, _) = pool.partition(&list);
    let visible: Vec<&str> = visible.to_vec();
    pool.place("key", true, 0, &visible);
    assert_eq!(pool.partition(&list).0, ["key", "a", "b"]);
    let visible: Vec<String> = pool
        .partition(&list)
        .0
        .iter()
        .map(|s| s.to_string())
        .collect();
    let visible: Vec<&str> = visible.iter().map(String::as_str).collect();
    pool.place("a", false, 0, &visible);
    let (members, others) = pool.partition(&list);
    assert_eq!(members, ["key", "b"]);
    assert_eq!(others, ["a"]);
    // Reordering within the pool.
    let visible: Vec<String> = members.iter().map(|s| s.to_string()).collect();
    let visible: Vec<&str> = visible.iter().map(String::as_str).collect();
    pool.place("b", true, 0, &visible);
    assert_eq!(pool.partition(&list).0, ["b", "key"]);
}

#[test]
fn hidden_members_keep_their_place() {
    let mut pool = AccountPool {
        members: vec!["gone".into(), "a".into()],
        excluded: vec![],
        ..Default::default()
    };
    let list = accounts(&[("a", true), ("b", true)]);
    pool.place("b", true, 0, &["a"]);
    assert!(pool.members.contains(&"gone".to_string()));
    assert_eq!(pool.partition(&list).0, ["b", "a"]);
}

#[test]
fn rotation_cycles_after_current_and_skips_excluded() {
    let pool = AccountPool {
        members: vec![],
        excluded: vec!["openai:openai-fox".into()],
        ..Default::default()
    };
    let labels: Vec<String> = ["openai-otter", "openai-fox", "openai-panda", "openai-wolf"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(
        pool.rotation("openai", Some("openai-panda"), &labels),
        ["openai-wolf", "openai-otter"]
    );
    assert_eq!(
        pool.rotation("openai", None, &labels),
        ["openai-otter", "openai-panda", "openai-wolf"]
    );
}
