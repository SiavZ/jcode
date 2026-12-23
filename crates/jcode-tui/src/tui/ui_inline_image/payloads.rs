// Purpose: Keep staged image payloads, restage missing ones and decode visible images on demand.
// Invariants: The registry is limited by entry count and bytes, and drops a payload once its image is decoded.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchor_buckets.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm_failures.rs
// └── external: std [runtime]
use super::anchor_buckets::ANCHORED_CACHE;
use super::prewarm_failures::PREWARM_FIT_FAILURES;
use crate::tui::mermaid;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

/// Ingest-time registry mapping image id -> (media_type, base64) so the draw
/// step can materialize bytes without threading payloads through the cached
/// prepared-frame model. Bounded; entries are cheap (two `String`s + id).
pub(super) static PAYLOAD_REGISTRY: LazyLock<Mutex<PayloadRegistry>> =
    LazyLock::new(|| Mutex::new(PayloadRegistry::new()));

/// Payloads can be dropped when images are hidden or when the staging byte
/// budget is exceeded. Prepared frames intentionally retain only image ids, so
/// a later draw asks the next prepare pass to restage the missing source from the
/// App's canonical image list instead of leaving a cold image blank forever.
static PAYLOAD_RESTAGE_IDS: LazyLock<Mutex<HashSet<u64>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

static PAYLOAD_RESTAGE_PENDING: AtomicBool = AtomicBool::new(false);

pub(super) static PAYLOAD_RESTAGE_ALL: AtomicBool = AtomicBool::new(false);

const PAYLOAD_RESTAGE_MAX: usize = 512;

pub(crate) fn payload_for_copy(id: u64) -> Option<(String, String)> {
    PAYLOAD_REGISTRY
        .lock()
        .ok()
        .and_then(|registry| registry.map.get(&id).cloned())
}

const PAYLOAD_REGISTRY_MAX: usize = 512;

/// Byte budget for the payload registry. Entries hold the *full base64
/// payload* (a 5 MB screenshot is ~6.7 MB of base64), so a pure entry-count
/// bound could still pin gigabytes of RAM across a screenshot-heavy session.
/// Evicted payloads are re-registered by the next prepare pass that resolves
/// the image, so the only cost of a tight budget is a string clone later.
pub(super) const PAYLOAD_REGISTRY_MAX_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct PayloadRegistry {
    pub(super) map: std::collections::HashMap<u64, (String, String)>,
    pub(super) order: std::collections::VecDeque<u64>,
    pub(super) total_bytes: usize,
}

impl PayloadRegistry {
    pub(super) fn new() -> Self {
        Self {
            map: std::collections::HashMap::new(),
            order: std::collections::VecDeque::new(),
            total_bytes: 0,
        }
    }

    /// Insert a payload. Returns true when the id was newly inserted (false
    /// when it was already registered).
    pub(super) fn insert(&mut self, id: u64, media_type: &str, data_b64: &str) -> bool {
        if self.map.contains_key(&id) {
            return false;
        }
        self.total_bytes = self
            .total_bytes
            .saturating_add(media_type.len() + data_b64.len());
        self.map
            .insert(id, (media_type.to_string(), data_b64.to_string()));
        self.order.push_back(id);
        // Evict oldest-first past either bound, but never the entry just
        // inserted: a single over-budget payload must stay resident or its
        // image could never materialize.
        while (self.order.len() > PAYLOAD_REGISTRY_MAX
            || self.total_bytes > PAYLOAD_REGISTRY_MAX_BYTES)
            && self.order.len() > 1
        {
            if let Some(old) = self.order.pop_front()
                && let Some((media_type, data_b64)) = self.map.remove(&old)
            {
                self.total_bytes = self
                    .total_bytes
                    .saturating_sub(media_type.len() + data_b64.len());
            }
        }
        true
    }

    pub(super) fn get(&self, id: u64) -> Option<(String, String)> {
        self.map.get(&id).cloned()
    }

    pub(super) fn remove(&mut self, id: u64) {
        if let Some((media_type, data_b64)) = self.map.remove(&id) {
            self.total_bytes = self
                .total_bytes
                .saturating_sub(media_type.len() + data_b64.len());
            if let Some(pos) = self.order.iter().position(|entry| *entry == id) {
                self.order.remove(pos);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.total_bytes = 0;
    }
}

/// Record an image payload so [`materialize_visible`] can decode it on demand.
///
/// Skipped entirely for images that are already materialized: their decoded
/// bytes live in the render cache (memory) and cache dir (disk), so staging
/// the base64 copy again would just hold multi-megabyte payloads resident
/// twice. [`materialize_visible`] rediscovers evicted entries from disk.
pub(crate) fn register_payload(id: u64, media_type: &str, data_b64: &str) {
    if let Ok(mut requested) = PAYLOAD_RESTAGE_IDS.lock() {
        requested.remove(&id);
        PAYLOAD_RESTAGE_PENDING.store(!requested.is_empty(), Ordering::Release);
    }
    if mermaid::inline_image_is_materialized(id) {
        return;
    }
    let newly_inserted = match PAYLOAD_REGISTRY.lock() {
        Ok(mut reg) => reg.insert(id, media_type, data_b64),
        Err(_) => false,
    };
    // A fresh payload may succeed where a previously evicted/corrupt one
    // failed, so give the prewarm pipeline its retries back.
    if newly_inserted {
        // The id hashes the complete payload, so re-registering the same id is
        // not fresh content. Keep ID-wide decode failures capped across staging
        // eviction; geometry preparation may still be retried.
        if let Ok(mut failures) = PREWARM_FIT_FAILURES.lock() {
            failures.retain(|req, _| req.id != id);
        }
    }
}

/// Drop the staged base64 payload for an image whose decoded bytes are now
/// persisted in the render cache; see [`register_payload`].
fn release_payload(id: u64) {
    if let Ok(mut reg) = PAYLOAD_REGISTRY.lock() {
        reg.remove(id);
    }
}

pub(in super::super) fn clear_staged_payloads() {
    let mut cleared = false;
    if let Ok(mut reg) = PAYLOAD_REGISTRY.lock() {
        cleared |= !reg.map.is_empty();
        reg.clear();
    }
    // `pin_images == false` returns before computing a replacement cache key.
    // Without invalidating this cache, re-enabling images can hit an old
    // stage_payloads=true result even though its payload registry was cleared,
    // permanently leaving unmaterialized images with nothing to decode.
    if let Ok(mut cache) = ANCHORED_CACHE.lock() {
        cleared |= cache.take().is_some();
    }
    if cleared {
        PAYLOAD_RESTAGE_ALL.store(true, Ordering::Release);
    }
}

fn request_payload_restage(id: u64) {
    let mut newly_requested = false;
    if let Ok(mut requested) = PAYLOAD_RESTAGE_IDS.lock() {
        if requested.len() >= PAYLOAD_RESTAGE_MAX && !requested.contains(&id) {
            requested.clear();
            PAYLOAD_RESTAGE_ALL.store(true, Ordering::Release);
            PAYLOAD_RESTAGE_PENDING.store(false, Ordering::Release);
            newly_requested = true;
        } else {
            newly_requested = requested.insert(id);
            PAYLOAD_RESTAGE_PENDING.store(true, Ordering::Release);
        }
    }
    if newly_requested {
        // Materialization normally happens on the worker. Wake the UI so the
        // next prepare pass can recover the evicted source from App state.
        crate::bus::Bus::global().publish(crate::bus::BusEvent::MermaidRenderCompleted);
    }
}

pub(super) fn payload_restage_requested(id: u64) -> bool {
    PAYLOAD_RESTAGE_ALL.load(Ordering::Acquire)
        || PAYLOAD_RESTAGE_IDS
            .lock()
            .map(|requested| requested.contains(&id))
            .unwrap_or(false)
}

/// Rare recovery path for payloads removed by the staging byte budget or an
/// image visibility toggle. The steady-state fast path is one relaxed atomic
/// load; only an actual miss clones/scans the App's image list.
pub(crate) fn restage_requested_payloads(app: &dyn crate::tui::TuiState) {
    if !app.pin_images() || !app.inline_images_visible() {
        return;
    }
    let restage_all = PAYLOAD_RESTAGE_ALL.swap(false, Ordering::AcqRel);
    if !restage_all && !PAYLOAD_RESTAGE_PENDING.load(Ordering::Acquire) {
        return;
    }
    let requested = if restage_all {
        HashSet::new()
    } else {
        PAYLOAD_RESTAGE_IDS
            .lock()
            .map(|ids| ids.clone())
            .unwrap_or_default()
    };
    if !restage_all && requested.is_empty() {
        PAYLOAD_RESTAGE_PENDING.store(false, Ordering::Release);
        return;
    }

    let mut restored = HashSet::new();
    for image in app.side_pane_images() {
        let id = mermaid::inline_image_id(&image.media_type, &image.data);
        if restage_all || requested.contains(&id) {
            register_payload(id, &image.media_type, &image.data);
            restored.insert(id);
        }
    }
    if let Ok(mut pending) = PAYLOAD_RESTAGE_IDS.lock() {
        pending.retain(|id| !restored.contains(id));
        PAYLOAD_RESTAGE_PENDING.store(!pending.is_empty(), Ordering::Release);
    }
}

/// Ensure the image with `id` is materialized (decoded + cached) so it can be
/// drawn. Returns true on success.
///
/// Steady-state frames hit a cheap in-memory presence probe (no payload clone,
/// no payload hash); only the first visible frame for an image pays the decode
/// + cache cost.
pub(crate) fn materialize_visible(id: u64) -> bool {
    if mermaid::inline_image_is_materialized(id) {
        return true;
    }
    if let Some((media_type, data_b64)) = PAYLOAD_REGISTRY.lock().ok().and_then(|reg| reg.get(id)) {
        let materialized = mermaid::materialize_inline_image_by_id(id, &media_type, &data_b64);
        if materialized.is_some() {
            // The decoded bytes now live in the render cache and cache dir;
            // holding the base64 copy too would double-count every image.
            release_payload(id);
            return true;
        }
        return false;
    }
    // No staged payload: either it was dropped after a successful
    // materialization and the render-cache entry has since been LRU-evicted
    // (restore it from the persisted cache file), or this is a mermaid
    // diagram whose PNG lives in the shared render cache/disk.
    if mermaid::rediscover_inline_image(id).is_some() {
        return true;
    }
    // Externally rendered images (LaTeX formulas, `read` of an image file) live
    // at a content-named path rather than a `{hash}_inline.*` file, so they need
    // their own recovery hook. Without it an LRU eviction of the render-cache
    // entry left the reserved placeholder rows permanently blank.
    if mermaid::rediscover_external_image(id).is_some() {
        return true;
    }
    if mermaid::get_cached_path(id).is_some() {
        return true;
    }
    request_payload_restage(id);
    false
}
