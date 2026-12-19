// Purpose: Select cached diagrams by profile or preferred width and evict old or targeted renditions.
// Invariants: Keep memory-only lookups free of filesystem probes and recognize every inline file extension during eviction.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// └── crates/jcode-tui-mermaid/src/render_profile.rs
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// └── crates/jcode-tui-mermaid/src/widget_fit.rs
use super::*;

use crate::diagram_cache::evict_render_cache_by_hash;

/// Drop all PNG render-cache entries (memory and on-disk files, every width
/// bucket and profile) for `content`, forcing the next render to rasterize
/// fresh. The width-aware cache lookup deliberately accepts wider cached PNGs
/// (`cached_width_satisfies`), which is right for resize reuse but wrong for
/// probes/tests that need deterministic geometry for a specific pane width.
pub fn evict_render_cache_for_content(content: &str) {
    evict_render_cache_by_hash(hash_content(content));
}

/// Test-only alias kept for the layout-tier cache tests: drop all PNG
/// render-cache entries for `hash` while the layout tier stays warm.
/// Simulates the bucket-crossing-resize / disk-eviction path.
#[cfg(test)]
pub(super) fn evict_render_cache_for_test(hash: u64) {
    evict_render_cache_by_hash(hash);
}

/// Test-only: insert a render-cache entry under the CURRENT render profile
/// (so a test can simulate a transcript render inside an aspect scope).
#[cfg(test)]
pub(super) fn insert_render_cache_entry_for_test(
    hash: u64,
    path: PathBuf,
    width: u32,
    height: u32,
) {
    if let Ok(mut cache) = RENDER_CACHE.lock() {
        cache.insert(
            hash,
            current_render_profile(),
            CachedDiagram {
                path,
                width,
                height,
            },
        );
    }
}

/// Test-only view of the hot-path in-memory lookup.
#[cfg(test)]
pub(super) fn get_cached_diagram_in_memory_for_test(hash: u64) -> Option<CachedDiagram> {
    get_cached_diagram_in_memory(hash)
}

pub(super) fn get_cached_diagram(hash: u64, min_width: Option<u32>) -> Option<CachedDiagram> {
    let profile = current_render_profile();
    let Ok(mut cache) = RENDER_CACHE.lock() else {
        return None;
    };
    if let Some(diagram) = cache.get(hash, min_width, Some(profile)) {
        return Some(diagram);
    }
    cache.get(hash, min_width, None)
}

/// In-memory-only render-cache lookup: returns the cached entry for `hash`
/// without touching the filesystem (no `path.exists()` stat, no `read_dir`
/// discovery). This is the hot-path lookup used by the inline-image scroll
/// renderer, which calls it for every visible and prefetched image *per frame*;
/// a per-frame stat syscall there shows up as tail-latency jank while scrolling
/// a transcript full of screenshots.
///
/// Correctness: a genuinely missing file degrades gracefully at the actual
/// decode point (`load_source_image`/`image::open` returns `None`, and the
/// stable-fit renderer falls back), so re-validating existence on every frame
/// buys nothing for the common case where the file is present.
pub(super) fn get_cached_diagram_in_memory(hash: u64) -> Option<CachedDiagram> {
    let profile = current_render_profile();
    let Ok(mut cache) = RENDER_CACHE.lock() else {
        return None;
    };
    cache
        .get_in_memory(hash, profile)
        .or_else(|| cache.get_in_memory(hash, RenderProfile::default()))
        // Transcript mermaid diagrams are rendered under an aspect-tagged
        // profile, but the draw path calls this outside that aspect scope.
        // Any cached PNG for the hash beats a permanently blank placeholder.
        .or_else(|| cache.get_in_memory_any_profile(hash))
}

pub(super) fn get_cached_diagram_prefer_width(
    hash: u64,
    min_width: Option<u32>,
) -> Option<CachedDiagram> {
    RENDER_CACHE.lock().map_or(None, |mut cache| {
        cache.get_preferred_width_or_any_in_memory(hash, min_width)
    })
}

pub(super) fn get_cached_diagram_for_profile(
    hash: u64,
    min_width: Option<u32>,
    profile: RenderProfile,
) -> Option<CachedDiagram> {
    let Ok(mut cache) = RENDER_CACHE.lock() else {
        return None;
    };
    cache.get(hash, min_width, Some(profile))
}

pub fn get_cached_path(hash: u64) -> Option<PathBuf> {
    get_cached_diagram(hash, None).map(|c| c.path)
}

/// Maximum age for cached files (3 days)
pub(super) const CACHE_MAX_AGE_SECS: u64 = 3 * 24 * 60 * 60;

/// Maximum total cache size (50 MB)
pub(super) const CACHE_MAX_SIZE_BYTES: u64 = 50 * 1024 * 1024;

/// File extensions the render/materialize paths write into the cache dir.
/// `evict_old_cache` must recognize every one of them: inline images keep
/// their source container format (`{hash}_inline.jpg` etc.), so an extension
/// missing here would never be evicted and leak on disk forever.
pub(super) const CACHE_FILE_EXTENSIONS: [&str; 7] =
    ["png", "jpg", "gif", "webp", "bmp", "ico", "img"];

/// Evict old cache files on startup.
pub fn evict_old_cache() {
    let cache_dir = match RENDER_CACHE.lock() {
        Ok(cache) => cache.cache_dir.clone(),
        Err(_) => return,
    };

    let Ok(entries) = fs::read_dir(&cache_dir) else {
        return;
    };

    let now = std::time::SystemTime::now();
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total_size: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| CACHE_FILE_EXTENSIONS.contains(&e))
            && let Ok(meta) = entry.metadata()
        {
            let size = meta.len();
            let modified = meta.modified().unwrap_or(now);
            files.push((path, size, modified));
            total_size += size;
        }
    }

    // Sort by modification time (oldest first)
    files.sort_by_key(|(_, _, modified)| *modified);

    let mut deleted_bytes: u64 = 0;

    for (path, size, modified) in &files {
        let age = now
            .duration_since(*modified)
            .unwrap_or(std::time::Duration::ZERO);
        let should_delete = age.as_secs() > CACHE_MAX_AGE_SECS
            || (total_size - deleted_bytes) > CACHE_MAX_SIZE_BYTES;

        if should_delete && fs::remove_file(path).is_ok() {
            deleted_bytes += size;
        }
    }
}
