// Purpose: Retain original and fitted image pixels under independent LRU budgets.
// Invariants: Check source paths, account decoded bytes on replacement and discard obsolete fitted variants.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/source_cache.rs
// └── external: image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/source_cache.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// └── crates/jcode-tui-mermaid/src/render_pipeline.rs
use super::*;

/// Cache decoded source images to avoid reloading from disk on every pan
pub(super) static SOURCE_CACHE: LazyLock<Mutex<SourceImageCache>> =
    LazyLock::new(|| Mutex::new(SourceImageCache::new()));

/// Cache images pre-scaled to their inline placeholder geometry. Non-Kitty
/// protocols cannot re-address a terminal-retained image like Kitty can, but
/// keeping this bounded decoded source lets scroll-only updates crop the visible
/// rows without re-decoding or re-scaling the complete screenshot.
pub(super) static FITTED_SOURCE_CACHE: LazyLock<Mutex<FittedSourceCache>> =
    LazyLock::new(|| Mutex::new(FittedSourceCache::new()));

/// Cache decoded source images for fast viewport cropping.
///
/// Sized to cover the viewport plus the inline-image look-ahead prefetch band
/// so scrolling back over recently seen screenshots reuses the decoded pixels
/// instead of re-opening and re-decoding the cached PNG from disk.
pub(super) const SOURCE_CACHE_MAX: usize = 16;
/// Exact decoded-byte budget for source images used by viewport and fit paths.
/// Count-only bounding is unsafe for heterogeneous images: sixteen 4K RGBA
/// screenshots are already roughly 500 MiB before allocator overhead.
pub(super) const SOURCE_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;

/// Pre-scaled sources are normally much smaller than their originals because
/// they are bounded by the inline placeholder. Keep a modest working set for
/// back-scrolling while preventing terminal resizes from accumulating variants.
pub(super) const FITTED_SOURCE_CACHE_MAX: usize = 16;
pub(super) const FITTED_SOURCE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

pub(super) struct SourceImageEntry {
    pub(super) path: PathBuf,
    pub(super) image: Arc<DynamicImage>,
    pub(super) decoded_bytes: usize,
}

pub(super) struct SourceImageCache {
    order: VecDeque<u64>,
    pub(super) entries: HashMap<u64, SourceImageEntry>,
    pub(super) total_decoded_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FittedSourceKey {
    pub(super) hash: u64,
    pub(super) target_cols: u16,
    pub(super) target_rows: u16,
    pub(super) font_size: (u16, u16),
}

pub(super) struct FittedSourceEntry {
    pub(super) source_path: PathBuf,
    pub(super) image: Arc<DynamicImage>,
    pub(super) decoded_bytes: usize,
}

pub(super) struct FittedSourceCache {
    order: VecDeque<FittedSourceKey>,
    pub(super) entries: HashMap<FittedSourceKey, FittedSourceEntry>,
    pub(super) total_decoded_bytes: usize,
}

impl SourceImageCache {
    pub(super) fn new() -> Self {
        Self {
            order: VecDeque::new(),
            entries: HashMap::new(),
            total_decoded_bytes: 0,
        }
    }

    fn touch(&mut self, hash: u64) {
        if let Some(pos) = self.order.iter().position(|h| *h == hash) {
            self.order.remove(pos);
        }
        self.order.push_back(hash);
    }

    pub(super) fn get(&mut self, hash: u64, expected_path: &Path) -> Option<Arc<DynamicImage>> {
        let img = match self.entries.get(&hash) {
            Some(entry) if entry.path == expected_path => Some(entry.image.clone()),
            Some(_) => {
                self.remove(hash);
                None
            }
            None => None,
        };
        if img.is_some() {
            self.touch(hash);
        }
        img
    }

    pub(super) fn insert(
        &mut self,
        hash: u64,
        path: PathBuf,
        image: DynamicImage,
    ) -> Arc<DynamicImage> {
        let decoded_bytes = image.as_bytes().len();
        self.insert_with_decoded_bytes(hash, path, image, decoded_bytes)
    }

    pub(super) fn insert_with_decoded_bytes(
        &mut self,
        hash: u64,
        path: PathBuf,
        image: DynamicImage,
        decoded_bytes: usize,
    ) -> Arc<DynamicImage> {
        self.remove(hash);
        let arc = Arc::new(image);
        self.total_decoded_bytes = self.total_decoded_bytes.saturating_add(decoded_bytes);
        self.entries.insert(
            hash,
            SourceImageEntry {
                path,
                image: arc.clone(),
                decoded_bytes,
            },
        );
        self.touch(hash);
        // Preserve one oversized source so a single large image can still draw
        // without thrashing between decode and immediate eviction.
        while (self.order.len() > SOURCE_CACHE_MAX
            || self.total_decoded_bytes > SOURCE_CACHE_MAX_BYTES)
            && self.order.len() > 1
        {
            if let Some(old) = self.order.pop_front()
                && let Some(old_entry) = self.entries.remove(&old)
            {
                self.total_decoded_bytes = self
                    .total_decoded_bytes
                    .saturating_sub(old_entry.decoded_bytes);
            }
        }
        arc
    }

    pub(super) fn remove(&mut self, hash: u64) {
        if let Some(old) = self.entries.remove(&hash) {
            self.total_decoded_bytes = self.total_decoded_bytes.saturating_sub(old.decoded_bytes);
        }
        if let Some(pos) = self.order.iter().position(|h| *h == hash) {
            self.order.remove(pos);
        }
    }

    pub(super) fn remove_if_path(&mut self, hash: u64, expected_path: &Path) {
        if self
            .entries
            .get(&hash)
            .is_some_and(|entry| entry.path == expected_path)
        {
            self.remove(hash);
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_decoded_bytes = 0;
    }
}

impl FittedSourceCache {
    pub(super) fn new() -> Self {
        Self {
            order: VecDeque::new(),
            entries: HashMap::new(),
            total_decoded_bytes: 0,
        }
    }

    fn touch(&mut self, key: FittedSourceKey) {
        if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }

    pub(super) fn get(
        &mut self,
        key: FittedSourceKey,
        source_path: &Path,
    ) -> Option<Arc<DynamicImage>> {
        let image = match self.entries.get(&key) {
            Some(entry) if entry.source_path == source_path => Some(entry.image.clone()),
            Some(_) => {
                self.remove_key(key);
                None
            }
            None => None,
        };
        if image.is_some() {
            self.touch(key);
        }
        image
    }

    pub(super) fn insert(
        &mut self,
        key: FittedSourceKey,
        source_path: PathBuf,
        image: DynamicImage,
    ) -> Arc<DynamicImage> {
        let decoded_bytes = image.as_bytes().len();
        self.insert_with_decoded_bytes(key, source_path, image, decoded_bytes)
    }

    pub(super) fn insert_with_decoded_bytes(
        &mut self,
        key: FittedSourceKey,
        source_path: PathBuf,
        image: DynamicImage,
        decoded_bytes: usize,
    ) -> Arc<DynamicImage> {
        // Only one placeholder geometry per image is useful after a resize. Drop
        // older variants immediately rather than waiting for global LRU pressure.
        self.remove_hash(key.hash);
        let image = Arc::new(image);
        self.total_decoded_bytes = self.total_decoded_bytes.saturating_add(decoded_bytes);
        self.entries.insert(
            key,
            FittedSourceEntry {
                source_path,
                image: image.clone(),
                decoded_bytes,
            },
        );
        self.order.push_back(key);
        // Preserve one oversized fitted source so the image remains drawable
        // instead of cycling through scale -> immediate eviction on every frame.
        while (self.order.len() > FITTED_SOURCE_CACHE_MAX
            || self.total_decoded_bytes > FITTED_SOURCE_CACHE_MAX_BYTES)
            && self.order.len() > 1
        {
            if let Some(old) = self.order.pop_front()
                && let Some(entry) = self.entries.remove(&old)
            {
                self.total_decoded_bytes =
                    self.total_decoded_bytes.saturating_sub(entry.decoded_bytes);
            }
        }
        image
    }

    fn remove_key(&mut self, key: FittedSourceKey) {
        if let Some(entry) = self.entries.remove(&key) {
            self.total_decoded_bytes = self.total_decoded_bytes.saturating_sub(entry.decoded_bytes);
        }
        if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
            self.order.remove(pos);
        }
    }

    pub(super) fn remove_hash(&mut self, hash: u64) {
        let keys: Vec<_> = self
            .entries
            .keys()
            .filter(|key| key.hash == hash)
            .copied()
            .collect();
        for key in keys {
            self.remove_key(key);
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_decoded_bytes = 0;
    }
}
