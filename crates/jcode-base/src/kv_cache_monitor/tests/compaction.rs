// Purpose: Check how provider compaction explains a cache miss.
// Invariants: Compaction never hides an independent change and its evidence ends at a retry or reset.
// Outbound module/file tree:
// crates/jcode-base/src/kv_cache_monitor/tests/compaction.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/kv_cache_monitor/miss.rs
// └── crates/jcode-base/src/kv_cache_monitor/tests.rs
use super::*;

#[test]
fn native_compaction_zero_read_is_an_expected_refresh() {
    let mut monitor = KvCacheMonitor::new();
    monitor.begin_request(route(), sig(&[10, 11]));
    monitor.finish_request(216_517, Some(216_064));
    monitor.begin_request(route(), sig(&[10, 11, 12]));
    monitor.note_provider_compaction();
    let miss = monitor.finish_request(204_393, Some(0)).expect("refresh");
    assert_eq!(miss.reason, MissReason::Compaction);
    assert_eq!(miss.expected_tokens, 216_517);
    assert_eq!(miss.read_tokens, 0);
    assert_eq!(
        miss.documented_cause.as_deref(),
        Some("provider_auto_compaction")
    );
    assert!(!miss.reason.harness_caused());
    assert!(
        miss.message()
            .starts_with("KV cache refresh [provider_auto_compaction]")
    );
    assert!(!miss.message().contains("likely a harness bug"));
    assert!(miss.message().contains("rebuilding cache is expected"));
    assert!(
        miss.message()
            .contains("previous reusable prefix ~217K tokens")
    );
    assert!(!miss.message().contains("tokens resent"));

    // Evidence belongs to this response only. A subsequent unexplained
    // zero read must still be reported, even after a compacted response.
    monitor.begin_request(route(), sig(&[10, 11, 12, 13]));
    let miss = monitor.finish_request(205_000, Some(0)).expect("real miss");
    assert_eq!(miss.reason, MissReason::ZeroRead);
    assert_eq!(miss.documented_cause, None);
}

#[test]
fn compaction_does_not_hide_independent_changes() {
    for expected in [
        MissReason::ModelSwitch,
        MissReason::SystemChanged,
        MissReason::ToolsChanged,
    ] {
        let mut monitor = KvCacheMonitor::new();
        warm(&mut monitor);
        let mut next_route = route();
        let mut next_sig = sig(&[99]);
        match expected {
            MissReason::ModelSwitch => next_route.model = "other".into(),
            MissReason::SystemChanged => next_sig.system_static_hash += 1,
            MissReason::ToolsChanged => next_sig.tools_hash += 1,
            _ => unreachable!(),
        }
        monitor.begin_request(next_route, next_sig);
        monitor.note_provider_compaction();
        let miss = monitor.finish_request(20_000, Some(0)).expect("miss");
        assert_eq!(miss.reason, expected);
    }
}

#[test]
fn compaction_evidence_does_not_survive_retry_or_reset() {
    let mut monitor = KvCacheMonitor::new();
    warm(&mut monitor);
    monitor.begin_request(route(), sig(&[10, 11, 12]));
    monitor.note_provider_compaction();
    monitor.begin_request(route(), sig(&[10, 11, 12]));
    assert_eq!(
        monitor.finish_request(52_000, Some(0)).unwrap().reason,
        MissReason::ZeroRead
    );
    monitor.note_provider_compaction(); // No pending request: no effect.
    monitor.reset();
    warm(&mut monitor);
    monitor.begin_request(route(), sig(&[10, 11, 12]));
    assert_eq!(
        monitor.finish_request(52_000, Some(0)).unwrap().reason,
        MissReason::ZeroRead
    );
}

#[test]
fn compaction_without_reported_loss_is_not_a_miss() {
    let mut monitor = KvCacheMonitor::new();
    warm(&mut monitor);
    monitor.begin_request(route(), sig(&[10, 11, 12]));
    monitor.note_provider_compaction();
    assert_eq!(monitor.finish_request(52_000, Some(50_000)), None);
    monitor.begin_request(route(), sig(&[99]));
    monitor.note_provider_compaction();
    assert_eq!(monitor.finish_request(20_000, None), None);
}
