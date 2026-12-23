// Purpose: Cache wrapped transcript bodies by every input that changes their layout.
// Invariants: An entry is reused only on an exact key. Regular entries stay within eight entries and 32 MB, larger bodies within two.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// └── external: std [runtime]
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct BodyCacheKey {
    pub(super) width: u16,
    pub(super) diff_mode: crate::config::DiffDisplayMode,
    pub(super) messages_version: u64,
    pub(super) diagram_mode: crate::config::DiagramDisplayMode,
    pub(super) centered: bool,
    pub(super) compact_thinking: bool,
    /// Mermaid render geometry depends on the scoped transcript/pane aspect
    /// profile as well as width. A vertical terminal resize can change this
    /// bucket without changing `width`, so it must invalidate the prepared body.
    pub(super) mermaid_aspect_bucket: Option<u16>,
    /// Whether inline images render at all (Alt+M hides them).
    pub(super) pin_images: bool,
    /// Whether inline images render expanded or as collapsed label stubs
    /// (Alt+Shift+I toggles; persisted).
    pub(super) inline_images_visible: bool,
    /// Signature of the inline image set; anchored images render inside the
    /// body, so the body must rebuild when images arrive or change.
    pub(super) images_signature: (usize, u64),
    /// Monotonic per-image expand-level version. Anchored images embed their
    /// expand-level geometry into the body, so a level change must rebuild the
    /// body exactly like an image-set change does.
    pub(super) expanded_images_version: u64,
    /// Live swarm-member data renders beneath the tool call that spawned each
    /// member. A change needs to refresh those rows, not the entire body.
    pub(super) swarm_members_signature: u64,
    pub(super) latex_rendering: crate::config::LatexRenderingMode,
    pub(super) show_link_urls: bool,
    pub(super) last_response_age_label: Option<String>,
}

#[derive(Clone)]
pub(super) struct BodyCacheEntry {
    pub(super) key: BodyCacheKey,
    pub(super) prepared: Arc<PreparedMessages>,
    pub(super) prepared_bytes: usize,
    pub(super) msg_count: usize,
    /// `compacted_hidden_user_prompts` at build time. Prepend (suffix) reuse
    /// renders absolute prompt numbers into the reused lines, so a rebuild that
    /// stitches older history above a cached suffix must verify numbering
    /// continuity against the offset the base was built with.
    pub(super) prompt_offset: usize,
    /// Includes queued prompts, which also affect baked-in prompt colors.
    pub(super) prompt_color_count: usize,
}

pub(super) const BODY_CACHE_MAX_ENTRIES: usize = 8;
// Keep enough room for a single large transcript snapshot so long sessions do not
// fall off a hard per-entry cache cliff and get rebuilt every frame.
pub(super) const BODY_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
const BODY_OVERSIZED_CACHE_MAX_ENTRIES: usize = 2;

#[derive(Default)]
pub(super) struct BodyCacheState {
    pub(super) entries: VecDeque<BodyCacheEntry>,
    pub(super) oversized_entries: VecDeque<BodyCacheEntry>,
}

impl BodyCacheState {
    fn total_bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.prepared_bytes).sum()
    }

    /// Returns the cached frame, its entry kind, and the byte estimate taken
    /// once at insert time. Re-estimating walks every wrapped line, which is
    /// milliseconds on long transcripts and used to run on every cache hit.
    pub(super) fn get_exact_with_kind(
        &mut self,
        key: &BodyCacheKey,
    ) -> Option<(Arc<PreparedMessages>, CacheEntryKind, usize)> {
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
    pub(super) fn get_exact(&mut self, key: &BodyCacheKey) -> Option<Arc<PreparedMessages>> {
        self.get_exact_with_kind(key)
            .map(|(prepared, _, _)| prepared)
    }

    #[cfg(test)]
    pub(super) fn insert(
        &mut self,
        key: BodyCacheKey,
        prepared: Arc<PreparedMessages>,
        msg_count: usize,
        prompt_offset: usize,
    ) {
        let prepared_bytes = estimate_prepared_messages_bytes(&prepared);
        self.insert_with_bytes(key, prepared, prepared_bytes, msg_count, prompt_offset, 0);
    }

    pub(super) fn insert_with_bytes(
        &mut self,
        key: BodyCacheKey,
        prepared: Arc<PreparedMessages>,
        prepared_bytes: usize,
        msg_count: usize,
        prompt_offset: usize,
        prompt_color_count: usize,
    ) {
        if prepared_bytes > BODY_CACHE_MAX_BYTES {
            if let Some(pos) = self
                .oversized_entries
                .iter()
                .position(|entry| entry.key == key)
            {
                self.oversized_entries.remove(pos);
            }
            self.oversized_entries.push_front(BodyCacheEntry {
                key,
                prepared,
                prepared_bytes,
                msg_count,
                prompt_offset,
                prompt_color_count,
            });
            while self.oversized_entries.len() > BODY_OVERSIZED_CACHE_MAX_ENTRIES {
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
        // An entry that differs only by an older `messages_version` can never
        // be an exact hit again, and the new entry is a better incremental
        // base for the same layout. Keeping it only holds memory.
        self.entries.retain(|entry| {
            !(entry.key.messages_version < key.messages_version
                && BodyCacheKey {
                    messages_version: key.messages_version,
                    ..entry.key.clone()
                } == key)
        });
        self.entries.push_front(BodyCacheEntry {
            key,
            prepared,
            prepared_bytes,
            msg_count,
            prompt_offset,
            prompt_color_count,
        });
        while self.entries.len() > BODY_CACHE_MAX_ENTRIES
            || self.total_bytes() > BODY_CACHE_MAX_BYTES
        {
            self.entries.pop_back();
        }
    }
}

static BODY_CACHE: OnceLock<Mutex<BodyCacheState>> = OnceLock::new();

pub(super) fn body_cache() -> &'static Mutex<BodyCacheState> {
    BODY_CACHE.get_or_init(|| Mutex::new(BodyCacheState::default()))
}
