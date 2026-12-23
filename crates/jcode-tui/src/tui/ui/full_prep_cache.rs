// Purpose: Cache complete prepared chat frames by layout and streaming state.
// Invariants: An entry is reused only on an exact key. Frames keyed on partial streaming text are dropped as soon as a newer frame arrives.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct FullPrepCacheKey {
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) diff_mode: crate::config::DiffDisplayMode,
    pub(super) messages_version: u64,
    pub(super) diagram_mode: crate::config::DiagramDisplayMode,
    pub(super) centered: bool,
    pub(super) compact_thinking: bool,
    /// The scoped Mermaid profile can also change when pane geometry changes
    /// while the transcript rectangle stays the same.
    pub(super) mermaid_aspect_bucket: Option<u16>,
    pub(super) is_processing: bool,
    pub(super) streaming_text_len: usize,
    pub(super) streaming_text_hash: u64,
    pub(super) batch_progress_hash: u64,
    pub(super) inline_images_signature: (usize, u64),
    /// Whether inline images render expanded or as collapsed label stubs.
    pub(super) inline_images_visible: bool,
    /// Per-image expand-level version; anchored image geometry is embedded in
    /// the prepared frame, so a level change must invalidate it.
    pub(super) expanded_images_version: u64,
    /// Signature of live swarm member cards embedded beneath spawn tool calls.
    pub(super) swarm_members_signature: u64,
    pub(super) latex_rendering: crate::config::LatexRenderingMode,
    pub(super) show_link_urls: bool,
    pub(super) last_response_age_label: Option<String>,
}

#[derive(Clone)]
pub(super) struct FullPrepCacheEntry {
    pub(super) key: FullPrepCacheKey,
    pub(super) prepared: Arc<PreparedChatFrame>,
    pub(super) prepared_bytes: usize,
}

pub(super) const FULL_PREP_CACHE_MAX_ENTRIES: usize = 4;
// Full prepared frames duplicate some body data, so give them enough headroom to
// retain the active large transcript instead of forcing full recomposition.
pub(super) const FULL_PREP_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
const FULL_PREP_OVERSIZED_CACHE_MAX_ENTRIES: usize = 2;

#[derive(Default)]
pub(super) struct FullPrepCacheState {
    pub(super) entries: VecDeque<FullPrepCacheEntry>,
    pub(super) oversized_entries: VecDeque<FullPrepCacheEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) enum CacheEntryKind {
    Regular,
    Oversized,
}

impl FullPrepCacheState {
    fn total_bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.prepared_bytes).sum()
    }

    /// Returns the cached frame, its entry kind, and the byte estimate taken
    /// once at insert time. Re-estimating walks every wrapped line, which is
    /// milliseconds on long transcripts and used to run on every cache hit.
    pub(super) fn get_exact_with_kind(
        &mut self,
        key: &FullPrepCacheKey,
    ) -> Option<(Arc<PreparedChatFrame>, CacheEntryKind, usize)> {
        if let Some(pos) = self.entries.iter().position(|entry| &entry.key == key) {
            let entry = self.entries.remove(pos)?;
            let found = (
                entry.prepared.clone(),
                CacheEntryKind::Regular,
                entry.prepared_bytes,
            );
            self.entries.push_front(entry);
            Some(found)
        } else {
            let pos = self
                .oversized_entries
                .iter()
                .position(|entry| &entry.key == key)?;
            let entry = self.oversized_entries.remove(pos)?;
            let found = (
                entry.prepared.clone(),
                CacheEntryKind::Oversized,
                entry.prepared_bytes,
            );
            self.oversized_entries.push_front(entry);
            Some(found)
        }
    }

    #[cfg(test)]
    pub(super) fn get_exact(&mut self, key: &FullPrepCacheKey) -> Option<Arc<PreparedChatFrame>> {
        self.get_exact_with_kind(key)
            .map(|(prepared, _, _)| prepared)
    }

    #[cfg(test)]
    pub(super) fn insert(&mut self, key: FullPrepCacheKey, prepared: Arc<PreparedChatFrame>) {
        let prepared_bytes = estimate_prepared_chat_frame_bytes(&prepared);
        self.insert_with_bytes(key, prepared, prepared_bytes);
    }

    pub(super) fn insert_with_bytes(
        &mut self,
        key: FullPrepCacheKey,
        prepared: Arc<PreparedChatFrame>,
        prepared_bytes: usize,
    ) {
        if prepared_bytes > FULL_PREP_CACHE_MAX_BYTES {
            if let Some(pos) = self
                .oversized_entries
                .iter()
                .position(|entry| entry.key == key)
            {
                self.oversized_entries.remove(pos);
            }
            self.oversized_entries.push_front(FullPrepCacheEntry {
                key,
                prepared,
                prepared_bytes,
            });
            while self.oversized_entries.len() > FULL_PREP_OVERSIZED_CACHE_MAX_ENTRIES {
                self.oversized_entries.pop_back();
            }
            return;
        }
        if let Some(pos) = self
            .oversized_entries
            .iter()
            .position(|entry| entry.key == key)
        {
            self.oversized_entries.remove(pos);
        }
        if let Some(pos) = self.entries.iter().position(|entry| entry.key == key) {
            self.entries.remove(pos);
        }
        // A frame keyed on partial streaming text can never be hit again once
        // the stream advances: text only grows, and the turn ending bumps
        // `messages_version`. Holding them just pins multi-MB snapshots of the
        // whole transcript (measured: 4 entries, 13.6 MB on one client).
        self.entries
            .retain(|entry| entry.key.streaming_text_len == 0);
        self.entries.push_front(FullPrepCacheEntry {
            key,
            prepared,
            prepared_bytes,
        });
        while self.entries.len() > FULL_PREP_CACHE_MAX_ENTRIES
            || self.total_bytes() > FULL_PREP_CACHE_MAX_BYTES
        {
            self.entries.pop_back();
        }
    }
}

static FULL_PREP_CACHE: OnceLock<Mutex<FullPrepCacheState>> = OnceLock::new();

pub(super) fn full_prep_cache() -> &'static Mutex<FullPrepCacheState> {
    FULL_PREP_CACHE.get_or_init(|| Mutex::new(FullPrepCacheState::default()))
}
