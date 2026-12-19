// Purpose: Verify stable digest values, append-only comparisons and age-based eviction of provider input snapshots.
// Invariants: Small maps keep stale entries. At the pruning threshold only fresh entries survive.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fingerprint/tests.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use serde_json::json;

#[test]
fn stable_hash_preserves_sha256_prefix_and_big_endian_order() {
    assert_eq!(stable_hash_str(""), 0xe3b0_c442_98fc_1c14);
    assert_eq!(stable_hash_str("abc"), 0xba78_16bf_8f01_cfea);
    assert_eq!(stable_hash_json(&json!([])), 0x4f53_cda1_8c2b_aa0c);
}

#[test]
fn prefix_matching_allows_append_only_growth() {
    assert!(prefix_matches(&[1, 2, 3], &[1, 2]));
}

#[test]
fn prefix_matching_detects_changed_prefix() {
    assert!(!prefix_matches(&[1, 9, 3], &[1, 2]));
    assert_eq!(common_prefix_len(&[1, 9, 3], &[1, 2]), 1);
}

#[test]
fn stale_baselines_are_pruned_once_map_is_large() {
    let snapshot = |age: std::time::Duration| ProviderInputSnapshot {
        request_hash: 0,
        item_hashes: vec![1, 2, 3],
        item_hashes_hash: 0,
        system_hash: None,
        tools_hash: None,
        captured_at: Instant::now().checked_sub(age).unwrap_or_else(Instant::now),
    };
    let old = BASELINE_MAX_AGE + std::time::Duration::from_secs(1);
    let mut small: HashMap<String, ProviderInputSnapshot> =
        HashMap::from([("old".to_string(), snapshot(old))]);
    prune_stale_baselines(&mut small);
    assert_eq!(small.len(), 1, "small maps are not scanned");

    let mut large: HashMap<String, ProviderInputSnapshot> = (0..BASELINE_PRUNE_THRESHOLD)
        .map(|i| (format!("old{i}"), snapshot(old)))
        .collect();
    large.insert("fresh".into(), snapshot(std::time::Duration::ZERO));
    prune_stale_baselines(&mut large);
    assert_eq!(large.keys().collect::<Vec<_>>(), vec!["fresh"]);
}

#[test]
fn json_hashes_are_content_sensitive() {
    assert_ne!(
        stable_hash_json(&json!({"a": 1})),
        stable_hash_json(&json!({"a": 2}))
    );
}
