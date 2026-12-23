// Purpose: Check payload budgets, prewarm failures, overflow and materialization.
// Invariants: Retry when another test clears the shared process image state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image_tests/payload_pipeline.rs
// └── crates/jcode-tui/src/tui/ui_inline_image_tests.rs
use super::*;

/// 1x1 transparent PNG used by the materialize tests below.
const MATERIALIZE_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/// Materialize `id`, retrying against unrelated parallel tests that wipe
/// the process-global image state (`mermaid::clear_image_state()` runs on
/// diagram geometry changes, zoom, and session-picker paths). Each retry
/// re-stages the payload because `register_payload` is skipped while an
/// image is materialized and a wipe can clear both stores at once.
fn materialize_with_retry<F: Fn() -> bool>(id: u64, check: F) {
    for _ in 0..100 {
        register_payload(id, "image/png", MATERIALIZE_PNG_B64);
        if materialize_visible(id) && check() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("image {id:#x} never reached the expected state despite retries");
}

#[test]
fn materialize_visible_probe_is_cheap_after_first_call() {
    let id = mermaid::inline_image_id("image/png", MATERIALIZE_PNG_B64);
    // Steady state: the in-memory probe alone must report ready, without
    // needing the payload registry at all.
    materialize_with_retry(id, || {
        mermaid::inline_image_is_materialized(id) && materialize_visible(id)
    });
}

#[test]
fn prefetch_is_noop_for_materialized_image_without_kitty() {
    // Without a Kitty picker the fit-state path is Unsupported, so a
    // materialized image has nothing to prewarm: prefetch must be a cheap
    // no-op (no panic, no scheduling) and the image stays materialized.
    let id = mermaid::inline_image_id("image/png", MATERIALIZE_PNG_B64);
    materialize_with_retry(id, || {
        prefetch(id, 80, 10);
        mermaid::inline_image_is_materialized(id)
    });
}

#[test]
fn ensure_drawable_true_for_materialized_image_without_kitty() {
    // In tests no picker is initialized, so the stable-fit path reports
    // Unsupported; a materialized image must still be drawable so the
    // fallback renderers can run.
    let id = mermaid::inline_image_id("image/png", MATERIALIZE_PNG_B64);
    materialize_with_retry(id, || ensure_drawable(id, 80, 10));
}

#[test]
fn payload_registry_roundtrips() {
    register_payload(0xDEAD_BEEF, "image/png", "AAAA");
    let got = PAYLOAD_REGISTRY.lock().unwrap().get(0xDEAD_BEEF);
    assert_eq!(got, Some(("image/png".to_string(), "AAAA".to_string())));
}

/// The registry holds full base64 payloads, so it must be bounded by bytes
/// as well as entry count, and eviction must keep the byte accounting and
/// the map/order queue in sync. A single over-budget payload must survive
/// (or its image could never materialize).
#[test]
fn payload_registry_evicts_by_byte_budget() {
    let mut reg = PayloadRegistry::new();
    // Payloads sized so ~5 of them exceed the byte budget long before the
    // 512-entry count bound.
    let payload = "x".repeat(PAYLOAD_REGISTRY_MAX_BYTES / 4);
    for id in 0..8u64 {
        reg.insert(id, "image/png", &payload);
        assert!(
            reg.total_bytes <= PAYLOAD_REGISTRY_MAX_BYTES || reg.order.len() == 1,
            "byte budget exceeded with {} entries / {} bytes",
            reg.order.len(),
            reg.total_bytes
        );
        assert_eq!(reg.map.len(), reg.order.len(), "map/order desynced");
    }
    // Newest payload always survives.
    assert!(reg.get(7).is_some(), "newest payload must not be evicted");
    // Oldest payloads were evicted to make room.
    assert!(reg.get(0).is_none(), "oldest payload should be evicted");
    // A single payload larger than the whole budget still gets stored.
    let mut solo = PayloadRegistry::new();
    let huge = "y".repeat(PAYLOAD_REGISTRY_MAX_BYTES + 1);
    solo.insert(99, "image/png", &huge);
    assert!(
        solo.get(99).is_some(),
        "an over-budget payload must stay resident so its image can draw"
    );
}

/// Re-registering a staged source may retry geometry preparation, but its
/// stable content id keeps corrupt-payload decode failures capped.
#[test]
fn reregistering_payload_resets_fit_failures() {
    const ID: u64 = 0xFA11_ED01;
    let req = PrewarmRequest {
        id: ID,
        target_cols: 80,
        target_rows: 16,
    };
    for _ in 0..PREWARM_FAILURE_MAX_ATTEMPTS {
        record_fit_failure(req);
    }
    assert!(
        prewarm_failures_exhausted(req),
        "failure memo should suspend prewarm after max attempts"
    );
    register_payload(ID, "image/png", "BBBB");
    assert!(
        !prewarm_failures_exhausted(req),
        "restaging may retry geometry preparation"
    );
    PAYLOAD_REGISTRY.lock().unwrap().remove(ID);
}

#[test]
fn prewarm_failures_are_scoped_to_geometry() {
    let failed = PrewarmRequest {
        id: 0xFA11_ED02,
        target_cols: 80,
        target_rows: 16,
    };
    for _ in 0..PREWARM_FAILURE_MAX_ATTEMPTS {
        record_fit_failure(failed);
    }
    let resized = PrewarmRequest {
        target_cols: 100,
        ..failed
    };
    assert!(prewarm_failures_exhausted(failed));
    assert!(
        !prewarm_failures_exhausted(resized),
        "a failed stale resize must not block preparation at the new geometry"
    );
    PREWARM_FIT_FAILURES.lock().unwrap().remove(&failed);
}

#[test]
fn materialize_failures_apply_across_resize_geometries() {
    let failed = PrewarmRequest {
        id: 0xFA11_ED03,
        target_cols: 80,
        target_rows: 16,
    };
    for _ in 0..PREWARM_FAILURE_MAX_ATTEMPTS {
        record_materialize_failure(failed.id);
    }
    let resized = PrewarmRequest {
        target_cols: 120,
        target_rows: 24,
        ..failed
    };
    assert!(prewarm_failures_exhausted(failed));
    assert!(
        prewarm_failures_exhausted(resized),
        "a corrupt payload must not get three more full decodes after every resize"
    );
    register_payload(failed.id, "image/png", "BBBB");
    assert!(
        prewarm_failures_exhausted(resized),
        "restaging identical content must not reset its ID-wide decode cap"
    );
    PAYLOAD_REGISTRY.lock().unwrap().remove(failed.id);
    PREWARM_MATERIALIZE_FAILURES
        .lock()
        .unwrap()
        .remove(&failed.id);
}

#[test]
fn overflow_slot_keeps_the_newest_request() {
    let first = PrewarmRequest {
        id: 1,
        target_cols: 80,
        target_rows: 16,
    };
    let newest = PrewarmRequest {
        id: 2,
        target_cols: 100,
        target_rows: 20,
    };
    let mut pending = None;
    assert!(pending.replace(first).is_none());
    assert_eq!(pending.replace(newest), Some(first));
    assert_eq!(pending, Some(newest));
}

/// Materialization must release the staged base64 payload (the decoded
/// bytes are persisted in the render cache + cache dir), and later
/// re-registrations for a materialized image must be no-ops so the payload
/// is never staged twice. Draws must keep working afterwards.
#[test]
fn materialize_releases_payload_and_blocks_restaging() {
    // Distinct payload so this test's id cannot collide with others.
    let id = mermaid::inline_image_id("image/png", MATERIALIZE_PNG_B64_RELEASE);
    register_payload(id, "image/png", MATERIALIZE_PNG_B64_RELEASE);
    assert!(
        PAYLOAD_REGISTRY.lock().unwrap().get(id).is_some(),
        "payload staged before materialization"
    );
    assert!(materialize_visible(id), "materialization succeeds");
    assert!(
        PAYLOAD_REGISTRY.lock().unwrap().get(id).is_none(),
        "payload must be released after materialization"
    );
    // Prepare passes keep calling register_payload; it must stay empty.
    register_payload(id, "image/png", MATERIALIZE_PNG_B64_RELEASE);
    assert!(
        PAYLOAD_REGISTRY.lock().unwrap().get(id).is_none(),
        "re-registering a materialized image must not restage its payload"
    );
    // And the image must still be drawable without the payload.
    assert!(
        materialize_visible(id),
        "materialized image stays visible after payload release"
    );
}

/// 1x1 red PNG distinct from `MATERIALIZE_PNG_B64` so payload-release
/// tests own their image id.
const MATERIALIZE_PNG_B64_RELEASE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

/// PayloadRegistry::remove must keep byte accounting and the eviction
/// queue in sync.
#[test]
fn payload_registry_remove_keeps_accounting_consistent() {
    let mut reg = PayloadRegistry::new();
    reg.insert(1, "image/png", "AAAA");
    reg.insert(2, "image/png", "BBBBBBBB");
    let bytes_with_both = reg.total_bytes;
    reg.remove(1);
    assert!(reg.get(1).is_none());
    assert_eq!(reg.map.len(), reg.order.len(), "map/order desynced");
    assert_eq!(
        reg.total_bytes,
        bytes_with_both - ("image/png".len() + "AAAA".len()),
        "byte accounting must shrink by exactly the removed entry"
    );
    // Removing an absent id is a no-op.
    reg.remove(42);
    assert_eq!(reg.map.len(), 1);
}
