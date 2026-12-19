// Purpose: Replay OpenAI and Gemini cache reads to distinguish rounding noise from persistent loss.
// Invariants: Preserve strict explicit-cache thresholds and flag implicit-cache regressions outside learned gaps.
// Outbound module/file tree:
// crates/jcode-base/src/kv_cache_monitor/tests/provider_tails.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/kv_cache_monitor/miss.rs
// └── crates/jcode-base/src/kv_cache_monitor/tests.rs
use super::*;

fn openai_route() -> RequestRoute {
    RequestRoute {
        provider: "openai-api".into(),
        model: "gpt-5.4".into(),
        upstream_provider: None,
        account: None,
        cache_ttl_secs: Some(1800),
        ttl_is_estimate: true,
    }
}

#[test]
fn observed_openai_partial_reads_do_not_prove_eviction_and_recover() {
    for (baseline, input, read, next_input, next_read) in [
        (19_970, 20_372, 4_352, 27_278, 20_352),
        (30_379, 30_743, 20_096, 32_143, 30_336),
    ] {
        let mut monitor = KvCacheMonitor::new();
        monitor.begin_request(openai_route(), sig(&[10]));
        assert!(monitor.finish_request(baseline, Some(0)).is_none());
        monitor.begin_request(openai_route(), sig(&[10, 11]));
        let miss = monitor
            .finish_request(input, Some(read))
            .expect("partial read");
        assert_eq!(miss.reason, MissReason::LowRead);
        assert_eq!(miss.missed_tokens, baseline - read);
        assert!(miss.detail.contains("cause unconfirmed"), "{}", miss.detail);
        assert!(!miss.detail.contains("so the provider"), "{}", miss.detail);
        monitor.begin_request(openai_route(), sig(&[10, 11, 12]));
        assert!(
            monitor
                .finish_request(next_input, Some(next_read))
                .is_none()
        );
    }
}

#[test]
fn openai_tail_block_rounding_is_not_a_miss() {
    // Observed: byte-identical append, 1024-token-block cache read shortfall.
    let mut monitor = KvCacheMonitor::new();
    monitor.begin_request(openai_route(), sig(&[10]));
    assert_eq!(monitor.finish_request(74_368, Some(73_344)), None);
    monitor.begin_request(openai_route(), sig(&[10, 11]));
    assert_eq!(monitor.finish_request(75_267, Some(73_344)), None);
    monitor.begin_request(openai_route(), sig(&[10, 11, 12]));
    assert_eq!(monitor.finish_request(76_900, Some(73_344)), None);
}

#[test]
fn openai_real_loss_is_still_reported() {
    let mut monitor = KvCacheMonitor::new();
    monitor.begin_request(openai_route(), sig(&[10]));
    monitor.finish_request(127_199, Some(127_000));
    monitor.begin_request(openai_route(), sig(&[10, 11]));
    let miss = monitor
        .finish_request(128_870, Some(110_208))
        .expect("16991-token loss");
    assert_eq!(miss.reason, MissReason::LowRead);
}

fn gemini_route() -> RequestRoute {
    RequestRoute {
        provider: "Antigravity".into(),
        model: "gemini-4-neon-low".into(),
        upstream_provider: None,
        account: None,
        cache_ttl_secs: None,
        ttl_is_estimate: true,
    }
}

/// Replay (reusable, read) pairs; returns the indices that were flagged.
fn replay(monitor: &mut KvCacheMonitor, calls: &[(u64, u64)]) -> Vec<usize> {
    let mut flagged = Vec::new();
    let mut hashes = vec![10u64];
    for (i, &(reusable, read)) in calls.iter().enumerate() {
        hashes.push(100 + i as u64);
        monitor.begin_request(gemini_route(), sig(&hashes));
        if monitor.finish_request(reusable, Some(read)).is_some() {
            flagged.push(i);
        }
    }
    flagged
}

/// Real Antigravity session (2026-11-21): unchanged prefix, reads grow
/// every call, tail gap 826-2057 tokens. None of these is a loss.
const ANTIGRAVITY_SESSION: &[(u64, u64)] = &[
    (21_135, 0),
    (21_193, 19_078),
    (32_053, 21_194),
    (32_945, 30_004),
    (34_593, 32_119),
    (35_921, 33_114),
    (36_353, 33_872),
    (37_941, 34_304),
    (39_438, 36_827),
    (41_113, 38_405),
    (41_439, 39_064),
];

#[test]
fn implicit_cache_tail_gap_is_not_a_miss() {
    let mut monitor = KvCacheMonitor::new();
    assert_eq!(
        replay(&mut monitor, ANTIGRAVITY_SESSION),
        Vec::<usize>::new()
    );
}

#[test]
fn implicit_cache_regression_is_a_miss() {
    let mut monitor = KvCacheMonitor::new();
    let mut calls = ANTIGRAVITY_SESSION.to_vec();
    // Read falls back to ~the system/tools prefix: a real loss.
    calls.push((41_800, 12_000));
    assert_eq!(replay(&mut monitor, &calls), vec![calls.len() - 1]);
}

#[test]
fn implicit_cache_stall_is_caught_as_outlier_gap() {
    let mut monitor = KvCacheMonitor::new();
    let mut calls = ANTIGRAVITY_SESSION.to_vec();
    // Reads stop growing while the conversation grows. The first stalled
    // call is within the learned tail gap; once the gap balloons past
    // anything this session normally shows, it is flagged.
    calls.push((48_000, 39_064));
    calls.push((55_000, 39_064));
    assert_eq!(replay(&mut monitor, &calls), vec![calls.len() - 1]);
}

#[test]
fn explicit_cache_keeps_strict_boundary_check() {
    let model = TailGapModel::default();
    assert!(model.is_miss("claude", 40_000, 38_900));
    assert!(!model.is_miss("claude", 40_000, 39_100));
}

#[test]
fn noise_floor_is_provider_specific() {
    assert_eq!(
        min_missed_tokens_for_provider("openai"),
        OPENAI_MIN_MISSED_TOKENS
    );
    assert_eq!(
        min_missed_tokens_for_provider("OpenAI"),
        OPENAI_MIN_MISSED_TOKENS
    );
    assert_eq!(
        min_missed_tokens_for_provider("openai-oauth"),
        OPENAI_MIN_MISSED_TOKENS
    );
    assert_eq!(min_missed_tokens_for_provider("claude"), MIN_MISSED_TOKENS);
    assert_eq!(
        min_missed_tokens_for_provider("Antigravity"),
        GEMINI_MIN_MISSED_TOKENS
    );
    assert_eq!(
        min_missed_tokens_for_provider("gemini"),
        GEMINI_MIN_MISSED_TOKENS
    );
}
