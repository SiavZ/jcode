// Purpose: Store computed diagram layouts and estimate their retained geometry and label bytes.
// Invariants: Exclude raster width from the layout key and account for theme, aspect and layout configuration.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── external: mermaid-rs-renderer [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// └── crates/jcode-tui-mermaid/src/render_pipeline.rs
#[cfg(feature = "renderer")]
use super::*;

/// Maximum in-memory LAYOUT_CACHE entries.
///
/// Unlike `RENDER_CACHE` (metadata-only), each entry owns a full mermaid
/// `Layout`: node/edge geometry plus label text blocks. Measured via
/// [`approx_layout_bytes`]: a small 5-node flowchart is ~4 KB and a
/// complexity-capped diagram (100 nodes / 99 edges) is ~75 KB, so 32 entries
/// are bounded by ~2.4 MB worst case and typically a few hundred KB. Layout
/// is the dominant render stage (~580 ms in a debug build for a medium
/// diagram vs ~125 ms PNG rasterization and ~0.2 ms SVG) and is
/// terminal-width independent, so caching it means a resize that crosses a PNG
/// width bucket only re-rasterizes instead of re-running parse+layout.
pub(super) const LAYOUT_CACHE_MAX: usize = 32;

/// Cache key for the layout tier. A layout depends on the diagram source, the
/// theme (text metrics via font family/size), the requested aspect goal, and
/// the effective spacing/density `LayoutConfig`, but *not* on the terminal
/// width, which only affects rasterization.
#[cfg(feature = "renderer")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct LayoutCacheKey {
    pub(super) source_hash: u64,
    pub(super) theme_fingerprint: u64,
    /// Aspect bucket (per-mille) carried by the ambient render profile.
    pub(super) profile: RenderProfile,
    /// Fingerprint of the effective spacing/density `LayoutConfig`.
    pub(super) layout_config_fingerprint: u64,
}

/// LRU cache of computed layouts (see [`LAYOUT_CACHE_MAX`] for sizing notes).
///
/// `render_svg_for_png` takes `&Layout`, so a cached layout is reusable across
/// any number of SVG/PNG renders at different output dimensions.
#[cfg(feature = "renderer")]
pub(super) struct LayoutCache {
    pub(super) entries: HashMap<LayoutCacheKey, Arc<Layout>>,
    pub(super) order: VecDeque<LayoutCacheKey>,
    /// Theme fingerprint of resident entries. A theme change clears the cache
    /// eagerly (stale-theme layouts would only ever waste LRU slots because
    /// the fingerprint is also part of the key).
    pub(super) theme_fingerprint: Option<u64>,
}

#[cfg(feature = "renderer")]
impl LayoutCache {
    pub(super) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            theme_fingerprint: None,
        }
    }

    /// Clear resident entries when the theme fingerprint changes.
    fn enforce_theme(&mut self, theme_fingerprint: u64) {
        if self.theme_fingerprint != Some(theme_fingerprint) {
            self.entries.clear();
            self.order.clear();
            self.theme_fingerprint = Some(theme_fingerprint);
        }
    }

    fn touch(&mut self, key: LayoutCacheKey) {
        if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }

    pub(super) fn get(&mut self, key: &LayoutCacheKey) -> Option<Arc<Layout>> {
        self.enforce_theme(key.theme_fingerprint);
        let layout = self.entries.get(key).cloned()?;
        self.touch(*key);
        Some(layout)
    }

    pub(super) fn insert(&mut self, key: LayoutCacheKey, layout: Arc<Layout>) {
        self.enforce_theme(key.theme_fingerprint);
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.entries.entry(key) {
            entry.insert(layout);
            self.touch(key);
        } else {
            self.entries.insert(key, layout);
            self.order.push_back(key);
            while self.order.len() > LAYOUT_CACHE_MAX {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.theme_fingerprint = None;
    }
}

/// Layout-tier cache: (source, theme, aspect, density config) -> computed layout.
#[cfg(feature = "renderer")]
static LAYOUT_CACHE: LazyLock<Mutex<LayoutCache>> =
    LazyLock::new(|| Mutex::new(LayoutCache::new()));

/// Fingerprint a serializable config/theme value. Stability across processes
/// is irrelevant (in-memory cache), only in-process consistency matters.
#[cfg(feature = "renderer")]
fn serialize_fingerprint<T: serde::Serialize>(value: &T) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match serde_json::to_string(value) {
        Ok(text) => text.hash(&mut hasher),
        Err(_) => std::any::type_name::<T>().hash(&mut hasher),
    }
    hasher.finish()
}

/// Build the effective `LayoutConfig` for a diagram of the given complexity.
/// Single source of truth for the render path and the layout cache key.
#[cfg(feature = "renderer")]
pub(super) fn build_layout_config(
    complexity: usize,
    render_profile: RenderProfile,
) -> LayoutConfig {
    // Adaptive spacing based on complexity
    let spacing_factor = if complexity > 30 { 1.2 } else { 1.0 };
    LayoutConfig {
        node_spacing: 80.0 * spacing_factor,
        rank_spacing: 80.0 * spacing_factor,
        node_padding_x: 40.0,
        node_padding_y: 20.0,
        preferred_aspect_ratio: render_profile.preferred_aspect_ratio(),
        ..Default::default()
    }
}

#[cfg(feature = "renderer")]
pub(super) fn layout_cache_key(
    source_hash: u64,
    theme: &Theme,
    layout_config: &LayoutConfig,
    profile: RenderProfile,
) -> LayoutCacheKey {
    LayoutCacheKey {
        source_hash,
        theme_fingerprint: serialize_fingerprint(theme),
        profile,
        layout_config_fingerprint: serialize_fingerprint(layout_config),
    }
}

#[cfg(feature = "renderer")]
pub(super) fn layout_cache_get(key: &LayoutCacheKey) -> Option<Arc<Layout>> {
    let cached = LAYOUT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key);
    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        if cached.is_some() {
            state.stats.layout_cache_hits += 1;
        } else {
            state.stats.layout_cache_misses += 1;
        }
    }
    cached
}

#[cfg(feature = "renderer")]
pub(super) fn layout_cache_insert(key: LayoutCacheKey, layout: Arc<Layout>) {
    LAYOUT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, layout);
}

/// Clear the layout tier (used by `mermaid:evict` / theme resets).
pub(super) fn clear_layout_cache() {
    #[cfg(feature = "renderer")]
    LAYOUT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

/// (entry count, approximate resident bytes) for the layout cache.
pub(super) fn layout_cache_usage() -> (usize, u64) {
    #[cfg(feature = "renderer")]
    {
        let cache = LAYOUT_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let bytes = cache
            .entries
            .values()
            .map(|layout| approx_layout_bytes(layout))
            .sum();
        (cache.entries.len(), bytes)
    }
    #[cfg(not(feature = "renderer"))]
    {
        (0, 0)
    }
}

#[cfg(feature = "renderer")]
fn text_block_bytes(block: &mermaid_rs_renderer::layout::TextBlock) -> u64 {
    std::mem::size_of::<mermaid_rs_renderer::layout::TextBlock>() as u64
        + block
            .lines
            .iter()
            .map(|line| line.len() as u64 + std::mem::size_of::<String>() as u64)
            .sum::<u64>()
}

/// Approximate resident size of a computed `Layout`.
///
/// Walks nodes (struct + id strings + label text blocks), edges (struct +
/// endpoint ids + routed points + labels), and subgraphs. Diagram-specific
/// payloads (`DiagramData::Sequence`, pie slices, ...) are counted only at
/// enum size, so this is a flowchart-accurate estimate and a lower bound for
/// other diagram kinds; those payloads scale with the same MAX_NODES/MAX_EDGES
/// caps, so the LAYOUT_CACHE_MAX budget analysis still holds.
#[cfg(feature = "renderer")]
fn approx_layout_bytes(layout: &Layout) -> u64 {
    use mermaid_rs_renderer::layout::{EdgeLayout, NodeLayout, SubgraphLayout};
    let mut bytes = std::mem::size_of::<Layout>() as u64;
    for (id, node) in &layout.nodes {
        bytes += std::mem::size_of::<NodeLayout>() as u64
            + id.len() as u64
            + node.id.len() as u64
            + text_block_bytes(&node.label);
    }
    for edge in &layout.edges {
        bytes += std::mem::size_of::<EdgeLayout>() as u64
            + edge.from.len() as u64
            + edge.to.len() as u64
            + (edge.points.len() as u64) * (std::mem::size_of::<(f32, f32)>() as u64);
        for label in [&edge.label, &edge.start_label, &edge.end_label]
            .into_iter()
            .flatten()
        {
            bytes += text_block_bytes(label);
        }
    }
    for subgraph in &layout.subgraphs {
        bytes += std::mem::size_of::<SubgraphLayout>() as u64
            + subgraph.label.len() as u64
            + text_block_bytes(&subgraph.label_block)
            + subgraph
                .nodes
                .iter()
                .map(|node| node.len() as u64 + std::mem::size_of::<String>() as u64)
                .sum::<u64>();
    }
    bytes
}

/// Test-only per-content layout computation counter. Unlike the global
/// hit/miss stats this is keyed by content hash, so parallel tests with
/// unique fixtures can assert exact layout counts without cross-test races.
#[cfg(all(test, feature = "renderer"))]
static LAYOUT_COMPUTATIONS: LazyLock<Mutex<HashMap<u64, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(all(test, feature = "renderer"))]
pub(super) fn record_layout_computation_for_test(hash: u64) {
    if let Ok(mut counts) = LAYOUT_COMPUTATIONS.lock() {
        *counts.entry(hash).or_insert(0) += 1;
    }
}

#[cfg(all(test, feature = "renderer"))]
pub(super) fn layout_computations_for_test(hash: u64) -> u64 {
    LAYOUT_COMPUTATIONS
        .lock()
        .map(|counts| counts.get(&hash).copied().unwrap_or(0))
        .unwrap_or(0)
}
