// Purpose: Track transmitted image identities, pending uploads and queued terminal deletions.
// Invariants: Bound unsent payload bytes and invalidate every classic geometry variant of the source hash.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/kitty_state.rs
// └── crates/jcode-tui-mermaid/src/protocol.rs
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// └── crates/jcode-tui-mermaid/src/render_pipeline.rs
use super::*;

/// Maximum number of Kitty virtual-placement state entries to keep.
///
/// Unlike `IMAGE_STATE` (which holds full decoded+encoded `StatefulProtocol`
/// data), a steady-state `KittyViewportState` entry is tiny: once its one-shot
/// `pending_transmit` payload has been drawn it is just metadata (a path, a u32
/// id, and a few dimensions, ~100 bytes). The terminal itself retains the
/// transmitted pixels, so keeping the id->geometry mapping warm lets a scroll
/// back over a long transcript of screenshots re-address the existing image with
/// unicode placeholders instead of paying a synchronous decode + scale + base64
/// re-transmit. We therefore size this far larger than `IMAGE_STATE_MAX` so the
/// scroll working set for a screenshot-heavy session stays warm; the memory cost
/// of the extra metadata entries is negligible.
pub(super) const KITTY_VIEWPORT_STATE_MAX: usize = 256;
/// Maximum encoded Kitty transmissions retained before their first draw.
///
/// A prewarmed state temporarily owns a base64 PNG escape payload. Count-only
/// eviction is not sufficient because a handful of high-resolution images can
/// otherwise retain hundreds of MiB while they are still off screen. Once a
/// state is drawn this drops to zero and only its tiny terminal id metadata
/// remains. As with the other byte-bounded caches, one oversized newest entry is
/// retained so a single large image can still make forward progress.
pub(super) const KITTY_VIEWPORT_PENDING_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Cache Kitty-specific viewport state so scroll-only updates can reuse the
/// same transmitted image data and adjust placeholders instead of rebuilding a
/// fresh cropped protocol payload on every tick.
pub(super) static KITTY_VIEWPORT_STATE: LazyLock<Mutex<KittyViewportCache>> =
    LazyLock::new(|| Mutex::new(KittyViewportCache::new()));

/// Terminal image ids whose Kitty allocations should be deleted on the next
/// image draw. Eviction can happen while only cache locks are available, so the
/// actual escape sequence is deferred until a render buffer is being built.
static KITTY_PENDING_DELETE_IDS: LazyLock<Mutex<VecDeque<u32>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Monotonic process-local Kitty image id allocator. Folding a 64-bit content
/// hash into 32 bits allowed unrelated images to alias and overwrite each other.
pub(super) static NEXT_KITTY_IMAGE_ID: AtomicU32 = AtomicU32::new(1);

pub(super) fn queue_kitty_delete(unique_id: u32) {
    if unique_id == 0 {
        return;
    }
    if let Ok(mut pending) = KITTY_PENDING_DELETE_IDS.lock()
        && !pending.contains(&unique_id)
    {
        pending.push_back(unique_id);
    }
}

fn queue_kitty_delete_if_transmitted(state: &KittyViewportState) {
    // A pending transmit has never reached the terminal, so there is no terminal
    // allocation to reclaim. Skipping it also keeps the deferred-delete queue
    // bounded naturally during large offscreen prewarm bursts.
    if state.pending_transmit.is_none() {
        queue_kitty_delete(state.unique_id);
    }
}

pub(super) fn take_kitty_delete_ids() -> Vec<u32> {
    KITTY_PENDING_DELETE_IDS
        .lock()
        .map_or_else(|_| Vec::new(), |mut pending| pending.drain(..).collect())
}

pub(super) fn state_hash(hash: u64, fit: Option<(u16, u16)>, font: (u16, u16)) -> u64 {
    if !protocol::use_classic_kitty() {
        return hash;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("classic-kitty", fit, font).hash(&mut hasher);
    // Keep the source hash recoverable from cached geometry, so invalidating
    // one diagram can remove every variant without a second unbounded index.
    hash ^ hasher.finish()
}

pub(super) struct KittyViewportState {
    pub(super) source_path: PathBuf,
    pub(super) zoom_percent: u8,
    pub(super) font_size: (u16, u16),
    pub(super) unique_id: u32,
    pub(super) full_cols: u16,
    pub(super) full_rows: u16,
    pub(super) pixel_size: (u32, u32),
    pub(super) pending_transmit: Option<String>,
    /// Exact bytes currently held by `pending_transmit`. Stored explicitly so
    /// cache accounting remains cheap and tests can exercise budget eviction
    /// without allocating multi-megabyte strings.
    pub(super) pending_transmit_bytes: usize,
    /// `Some((cols, rows))` when this entry was built by the inline fit path
    /// (image pre-scaled to fit a placeholder region); `None` for the zoomable
    /// diagram viewport path. Keeps the two users of this cache from
    /// mistaking each other's transmitted pixels.
    pub(super) fit_target: Option<(u16, u16)>,
}

pub(super) struct KittyViewportCache {
    pub(super) entries: HashMap<u64, KittyViewportState>,
    /// Monotonic recency stamps make the per-frame hit path O(1). Finding the
    /// oldest entry is O(n) only during insertion/eviction, where PNG scaling
    /// and encoding dominate and the cache is capped at 256 entries.
    recency: HashMap<u64, u64>,
    clock: u64,
    pub(super) total_pending_transmit_bytes: usize,
}

impl KittyViewportCache {
    pub(super) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            recency: HashMap::new(),
            clock: 0,
            total_pending_transmit_bytes: 0,
        }
    }

    fn touch(&mut self, hash: u64) {
        self.clock = self.clock.saturating_add(1);
        self.recency.insert(hash, self.clock);
    }

    fn oldest_hash(&self) -> Option<u64> {
        self.recency
            .iter()
            .min_by_key(|(_, stamp)| *stamp)
            .map(|(hash, _)| *hash)
    }

    pub(super) fn get_mut(&mut self, hash: u64) -> Option<&mut KittyViewportState> {
        if self.entries.contains_key(&hash) {
            self.touch(hash);
            self.entries.get_mut(&hash)
        } else {
            None
        }
    }

    pub(super) fn insert(&mut self, hash: u64, state: KittyViewportState) {
        let pending_bytes = state.pending_transmit_bytes;
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.entries.entry(hash) {
            let old = entry.insert(state);
            self.total_pending_transmit_bytes = self
                .total_pending_transmit_bytes
                .saturating_sub(old.pending_transmit_bytes)
                .saturating_add(pending_bytes);
            if entry.get().unique_id != old.unique_id {
                queue_kitty_delete_if_transmitted(&old);
            }
            self.touch(hash);
        } else {
            self.entries.insert(hash, state);
            self.total_pending_transmit_bytes = self
                .total_pending_transmit_bytes
                .saturating_add(pending_bytes);
            self.touch(hash);
        }
        while (self.entries.len() > KITTY_VIEWPORT_STATE_MAX
            || self.total_pending_transmit_bytes > KITTY_VIEWPORT_PENDING_MAX_BYTES)
            && self.entries.len() > 1
        {
            if let Some(old) = self.oldest_hash()
                && let Some(old_state) = self.entries.remove(&old)
            {
                self.recency.remove(&old);
                self.total_pending_transmit_bytes = self
                    .total_pending_transmit_bytes
                    .saturating_sub(old_state.pending_transmit_bytes);
                queue_kitty_delete_if_transmitted(&old_state);
            }
        }
    }

    pub(super) fn take_pending_transmit(&mut self, hash: u64) -> Option<(u32, Option<String>)> {
        let state = self.get_mut(hash)?;
        let unique_id = state.unique_id;
        let pending = state.pending_transmit.take();
        let pending_bytes = std::mem::take(&mut state.pending_transmit_bytes);
        self.total_pending_transmit_bytes = self
            .total_pending_transmit_bytes
            .saturating_sub(pending_bytes);
        Some((unique_id, pending))
    }

    #[cfg(feature = "renderer")]
    pub(super) fn remove(&mut self, hash: &u64) {
        let variants = if protocol::use_classic_kitty() {
            self.entries
                .iter()
                .filter_map(|(key, state)| {
                    (state_hash(*hash, state.fit_target, state.font_size) == *key).then_some(*key)
                })
                .collect::<Vec<_>>()
        } else {
            vec![*hash]
        };
        for hash in variants {
            if let Some(state) = self.entries.remove(&hash) {
                self.total_pending_transmit_bytes = self
                    .total_pending_transmit_bytes
                    .saturating_sub(state.pending_transmit_bytes);
                queue_kitty_delete_if_transmitted(&state);
            }
            self.recency.remove(&hash);
        }
    }

    pub(super) fn clear(&mut self) {
        for state in self.entries.values() {
            queue_kitty_delete_if_transmitted(state);
        }
        self.entries.clear();
        self.recency.clear();
        self.clock = 0;
        self.total_pending_transmit_bytes = 0;
    }
}
