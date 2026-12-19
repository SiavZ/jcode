// Purpose: Keep a bounded rendition index and discover matching cached PNG files by width and profile.
// Invariants: Remember insufficient widths until insertion and avoid repeated disk checks on memory hits.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// └── crates/jcode-tui-mermaid/src/render_profile.rs
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/inline_levels.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime/protocol_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// └── crates/jcode-tui-mermaid/src/render_pipeline.rs
use super::*;

/// Maximum in-memory RENDER_CACHE entries (metadata only, not images).
///
/// Each entry is just `(hash, profile) -> (path, width, height)` (well under a
/// few hundred bytes), so this can be generous. It must comfortably exceed the
/// number of inline screenshots a single transcript can accumulate: the
/// inline-image scroll path looks images up here by id on the hot path
/// (`get_cached_diagram_in_memory`), and an eviction forces a re-materialize
/// (decode + cache-file write) round trip the next time that image scrolls into
/// view, which shows up as a scroll hitch on screenshot-heavy sessions.
pub(super) const RENDER_CACHE_MAX: usize = 512;
/// Reuse a cached PNG only if it's at least this fraction of requested width.
/// This avoids visibly blurry upscaling after terminal/pane resizes.
const CACHE_WIDTH_MATCH_PERCENT: u32 = 85;
/// Quantize requested Mermaid render widths so tiny pane-width changes, like a
/// 1-cell scrollbar reservation, reuse the same cold render/cache entry.
pub(super) const RENDER_WIDTH_BUCKET_CELLS: u32 = 4;

/// Cache for rendered mermaid diagrams
pub(super) static RENDER_CACHE: LazyLock<Mutex<MermaidCache>> =
    LazyLock::new(|| Mutex::new(MermaidCache::new()));

/// Get PNG dimensions from file
pub(super) fn get_png_dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read as _;

    let mut header = [0u8; 24];
    let mut file = fs::File::open(path).ok()?;
    file.read_exact(&mut header).ok()?;
    if &header[0..8] == b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        let height = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
        return Some((width, height));
    }
    None
}

/// Mermaid rendering cache
pub(super) struct MermaidCache {
    /// Map from content hash to rendered PNG info
    pub(super) entries: HashMap<(u64, RenderProfile), CachedDiagram>,
    /// Insertion order for LRU eviction
    pub(super) order: VecDeque<(u64, RenderProfile)>,
    /// Cache directory
    pub(super) cache_dir: PathBuf,
    /// Largest requested width for which disk discovery found no satisfying
    /// rendition. This preserves the zero-I/O steady-state fallback for uploads
    /// while allowing a pane expansion to discover an already-rendered wider PNG
    /// exactly once. A later insert clears the memo for that content hash.
    pub(super) width_miss_floor: HashMap<u64, u32>,
}

#[derive(Clone)]
pub(super) struct CachedDiagram {
    pub(super) path: PathBuf,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl MermaidCache {
    pub(super) fn new() -> Self {
        let cache_dir = jcode_env::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("jcode")
            .join("mermaid");

        let _ = fs::create_dir_all(&cache_dir);

        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            cache_dir,
            width_miss_floor: HashMap::new(),
        }
    }

    fn touch(&mut self, key: (u64, RenderProfile)) {
        if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }

    pub(super) fn get(
        &mut self,
        hash: u64,
        min_width: Option<u32>,
        profile: Option<RenderProfile>,
    ) -> Option<CachedDiagram> {
        if let Some(profile) = profile {
            return self.get_exact_profile(hash, min_width, profile);
        }

        if let Some((key, existing)) = self.order.iter().rev().find_map(|key| {
            let (entry_hash, _) = *key;
            let existing = self.entries.get(key)?;
            if entry_hash == hash && cached_width_satisfies(existing.width, min_width) {
                Some((*key, existing.clone()))
            } else {
                None
            }
        }) {
            if existing.path.exists() {
                super::record_cache_stat_syscall();
                self.touch(key);
                return Some(existing);
            }
            super::record_cache_stat_syscall();
            self.entries.remove(&key);
            if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
                self.order.remove(pos);
            }
        }

        if let Some(found) = self.discover_on_disk(hash, min_width, None) {
            self.insert(hash, RenderProfile::default(), found.clone());
            return Some(found);
        }

        None
    }

    fn get_exact_profile(
        &mut self,
        hash: u64,
        min_width: Option<u32>,
        profile: RenderProfile,
    ) -> Option<CachedDiagram> {
        let key = (hash, profile);
        if let Some(existing) = self.entries.get(&key).cloned() {
            super::record_cache_stat_syscall();
            if existing.path.exists() && cached_width_satisfies(existing.width, min_width) {
                self.touch(key);
                return Some(existing);
            }
            self.entries.remove(&key);
            if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
                self.order.remove(pos);
            }
        }

        if let Some(found) = self.discover_on_disk(hash, min_width, Some(profile)) {
            self.insert(hash, profile, found.clone());
            return Some(found);
        }

        None
    }

    /// In-memory-only lookup for `(hash, profile)`: returns a clone of the
    /// cached entry if present, without any `path.exists()` stat or on-disk
    /// discovery. Marks the entry as recently used so the hot scroll path keeps
    /// the working set warm in the LRU.
    pub(super) fn get_in_memory(
        &mut self,
        hash: u64,
        profile: RenderProfile,
    ) -> Option<CachedDiagram> {
        let key = (hash, profile);
        let existing = self.entries.get(&key).cloned()?;
        self.touch(key);
        Some(existing)
    }

    /// In-memory-only lookup for `hash` under ANY render profile (most
    /// recently used wins). Still no filesystem access. Needed by the inline
    /// draw path: a transcript mermaid render lands under an aspect-tagged
    /// profile, while the draw thread runs outside that aspect scope, so an
    /// exact-profile lookup would never find it.
    pub(super) fn get_in_memory_any_profile(&mut self, hash: u64) -> Option<CachedDiagram> {
        self.get_in_memory_any_profile_for_width(hash, None)
    }

    fn get_in_memory_any_profile_for_width(
        &mut self,
        hash: u64,
        min_width: Option<u32>,
    ) -> Option<CachedDiagram> {
        let key = self
            .order
            .iter()
            .rev()
            .find(|key| {
                key.0 == hash
                    && self
                        .entries
                        .get(key)
                        .is_some_and(|entry| cached_width_satisfies(entry.width, min_width))
            })
            .copied()?;
        let existing = self.entries.get(&key).cloned()?;
        self.touch(key);
        Some(existing)
    }

    pub(super) fn get_preferred_width_or_any_in_memory(
        &mut self,
        hash: u64,
        min_width: Option<u32>,
    ) -> Option<CachedDiagram> {
        if let Some(existing) = self.get_in_memory_any_profile_for_width(hash, min_width) {
            return Some(existing);
        }
        let Some(min_width) = min_width.filter(|width| *width > 0) else {
            return self.get_in_memory_any_profile(hash);
        };

        let already_missed = self
            .width_miss_floor
            .get(&hash)
            .is_some_and(|missed_width| *missed_width >= min_width);
        if !already_missed {
            if let Some(found) = self.discover_on_disk(hash, Some(min_width), None) {
                let profile = parse_cache_filename(&found.path)
                    .map(|(_, _, profile)| profile)
                    .unwrap_or_default();
                self.insert(hash, profile, found.clone());
                return Some(found);
            }
            if self.width_miss_floor.len() >= RENDER_CACHE_MAX
                && !self.width_miss_floor.contains_key(&hash)
            {
                self.width_miss_floor.clear();
            }
            self.width_miss_floor
                .entry(hash)
                .and_modify(|width| *width = (*width).max(min_width))
                .or_insert(min_width);
        }

        self.get_in_memory_any_profile(hash)
    }

    pub(super) fn insert(&mut self, hash: u64, profile: RenderProfile, diagram: CachedDiagram) {
        self.width_miss_floor.remove(&hash);
        let key = (hash, profile);
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.entries.entry(key) {
            entry.insert(diagram);
            self.touch(key);
        } else {
            self.entries.insert(key, diagram);
            self.order.push_back(key);
            while self.order.len() > RENDER_CACHE_MAX {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
    }

    #[cfg(feature = "renderer")]
    pub(super) fn cache_path(
        &self,
        hash: u64,
        target_width: u32,
        profile: RenderProfile,
    ) -> PathBuf {
        // Include target width in filename for size-specific caching
        let suffix = profile.cache_suffix().unwrap_or_default();
        self.cache_dir
            .join(format!("{:016x}_w{}{}.png", hash, target_width, suffix))
    }

    fn discover_on_disk(
        &self,
        hash: u64,
        min_width: Option<u32>,
        profile: Option<RenderProfile>,
    ) -> Option<CachedDiagram> {
        let mut candidates: Vec<(PathBuf, u32, RenderProfile)> = Vec::new();
        super::record_cache_stat_syscall();
        let entries = fs::read_dir(&self.cache_dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                continue;
            }
            let Some((file_hash, width_hint, file_profile)) = parse_cache_filename(&path) else {
                continue;
            };
            if file_hash == hash && profile.is_none_or(|profile| profile == file_profile) {
                candidates.push((path, width_hint, file_profile));
            }
        }
        if candidates.is_empty() {
            return None;
        }

        let selected = if let Some(min_w) = min_width {
            candidates
                .iter()
                .filter(|(_, w, _)| cached_width_satisfies(*w, Some(min_w)))
                .min_by_key(|(_, w, _)| *w)
                .cloned()?
        } else {
            candidates
                .iter()
                .max_by_key(|(_, w, _)| *w)
                .cloned()
                .unwrap_or_else(|| candidates[0].clone())
        };

        let (path, width_hint, _) = selected;
        let (width, height) = get_png_dimensions(&path).unwrap_or((width_hint, width_hint));
        Some(CachedDiagram {
            path,
            width,
            height,
        })
    }
}

pub(super) fn cached_width_satisfies(width: u32, min_width: Option<u32>) -> bool {
    let Some(min_width) = min_width else {
        return true;
    };
    if min_width == 0 {
        return true;
    }
    width.saturating_mul(100) >= min_width.saturating_mul(CACHE_WIDTH_MATCH_PERCENT)
}

fn parse_cache_filename(path: &Path) -> Option<(u64, u32, RenderProfile)> {
    let stem = path.file_stem()?.to_str()?;
    let (hash_hex, width_part) = stem.split_once("_w")?;
    let hash = u64::from_str_radix(hash_hex, 16).ok()?;
    let (width_text, profile) = if let Some((width, aspect)) = width_part.split_once("_a") {
        let aspect = aspect.parse::<u16>().ok()?;
        (
            width,
            RenderProfile {
                preferred_aspect_per_mille: Some(aspect),
            },
        )
    } else {
        (width_part, RenderProfile::default())
    };
    let width = width_text.parse::<u32>().ok()?;
    Some((hash, width, profile))
}

pub(super) fn evict_render_cache_by_hash(hash: u64) {
    let mut cache = RENDER_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let keys: Vec<(u64, RenderProfile)> = cache
        .entries
        .keys()
        .filter(|(entry_hash, _)| *entry_hash == hash)
        .copied()
        .collect();
    for key in keys {
        if let Some(entry) = cache.entries.remove(&key) {
            let _ = fs::remove_file(&entry.path);
        }
        if let Some(pos) = cache.order.iter().position(|entry| *entry == key) {
            cache.order.remove(pos);
        }
    }
    // Also delete on-disk files not resident in memory: `discover_on_disk`
    // would otherwise resurrect them on the next lookup.
    if let Ok(entries) = fs::read_dir(&cache.cache_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some((file_hash, _, _)) = parse_cache_filename(&path)
                && file_hash == hash
            {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

#[cfg(test)]
mod width_selection_tests {
    use super::*;

    fn test_cache(name: &str) -> MermaidCache {
        let cache_dir = std::env::temp_dir().join(format!(
            "jcode-mermaid-width-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&cache_dir);
        fs::create_dir_all(&cache_dir).expect("create cache fixture");
        MermaidCache {
            entries: HashMap::new(),
            order: VecDeque::new(),
            cache_dir,
            width_miss_floor: HashMap::new(),
        }
    }

    #[test]
    fn pane_expansion_prefers_wider_disk_rendition_then_memoizes_misses() {
        const HASH: u64 = 0xA11C_E55D_1A6A_0001;
        let mut cache = test_cache("prefer-wide");
        let narrow = CachedDiagram {
            path: cache.cache_dir.join(format!("{HASH:016x}_w100.png")),
            width: 100,
            height: 50,
        };
        cache.insert(
            HASH,
            RenderProfile {
                preferred_aspect_per_mille: Some(1000),
            },
            narrow,
        );
        let wide_path = cache.cache_dir.join(format!("{HASH:016x}_w220.png"));
        fs::write(&wide_path, []).expect("write wider cache fixture");

        let selected = cache
            .get_preferred_width_or_any_in_memory(HASH, Some(200))
            .expect("wider rendition");
        assert_eq!(selected.width, 220);

        fs::remove_file(&wide_path).expect("remove wider fixture");
        cache.entries.retain(|_, entry| entry.width == 100);
        cache.order.retain(|key| cache.entries.contains_key(key));
        let selected = cache
            .get_preferred_width_or_any_in_memory(HASH, Some(300))
            .expect("narrow fallback");
        assert_eq!(selected.width, 100);
        assert_eq!(cache.width_miss_floor.get(&HASH), Some(&300));
        let selected_again = cache
            .get_preferred_width_or_any_in_memory(HASH, Some(300))
            .expect("memoized narrow fallback");
        assert_eq!(selected_again.width, 100);
        assert_eq!(cache.width_miss_floor.get(&HASH), Some(&300));

        let _ = fs::remove_dir_all(&cache.cache_dir);
    }
}
