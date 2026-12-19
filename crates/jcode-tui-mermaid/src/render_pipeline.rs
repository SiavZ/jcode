// Purpose: Resolve a cached diagram or parse, lay out and rasterize its source at the requested size.
// Invariants: Enforce complexity limits, serialize renderer work and invalidate stale image state after replacing pixels.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/inline_levels.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// ├── crates/jcode-tui-mermaid/src/svg_size.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: mermaid-rs-renderer [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/examples/plan_graph_probe.rs
// ├── crates/jcode-tui-mermaid/examples/swarm_plan_stress.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_cross_width_parity.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_memory_probe.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_pixel_parity.rs
// └── crates/jcode-tui-mermaid/tests/layout_cache_resize_probe.rs
use super::*;

#[cfg(all(test, feature = "renderer"))]
use crate::layout_cache::record_layout_computation_for_test;
#[cfg(feature = "renderer")]
use crate::{
    layout_cache::{build_layout_config, layout_cache_get, layout_cache_insert, layout_cache_key},
    svg_size::render_svg_for_png,
};

#[cfg(feature = "renderer")]
#[derive(Debug, Clone, Copy, Default)]
struct RenderStageBreakdown {
    parse_ms: f32,
    layout_ms: f32,
    svg_ms: f32,
    png_ms: f32,
    measured_width: u32,
    measured_height: u32,
    viewbox_width: u32,
    viewbox_height: u32,
}

#[cfg(feature = "renderer")]
fn invalidate_cached_image(hash: u64) {
    if let Ok(mut state) = IMAGE_STATE.lock() {
        state.remove(&hash);
    }
    if let Ok(mut kitty) = KITTY_VIEWPORT_STATE.lock() {
        kitty.remove(&hash);
    }
    if let Ok(mut source) = SOURCE_CACHE.lock() {
        source.remove(hash);
    }
    if let Ok(mut fitted) = FITTED_SOURCE_CACHE.lock() {
        fitted.remove_hash(hash);
    }
}

/// Result of attempting to render a mermaid diagram
pub enum RenderResult {
    /// Successfully rendered to image - includes content hash for state lookup
    Image {
        hash: u64,
        path: PathBuf,
        width: u32,
        height: u32,
    },
    /// Error during rendering
    Error(String),
}

/// Check if a code block language is mermaid
pub fn is_mermaid_lang(lang: &str) -> bool {
    let lang_lower = lang.to_lowercase();
    let is_mermaid = lang_lower == "mermaid" || lang_lower.starts_with("mermaid");
    if is_mermaid {
        // First sighting of mermaid content anywhere (streaming markdown,
        // transcript render, pinned pane) kicks off the system font-DB load in
        // the background so the eventual PNG render finds it warm. Doing this
        // here instead of at startup keeps diagram-free sessions from paying
        // the font scan at all. OnceLock-guarded: only the first call spawns.
        super::runtime::prewarm_svg_font_db_async();
    }
    is_mermaid
}

/// Maximum allowed nodes in a diagram (prevents OOM on complex diagrams)
pub(super) const MAX_NODES: usize = 100;
/// Maximum allowed edges in a diagram
pub(super) const MAX_EDGES: usize = 200;

/// Count nodes and edges in mermaid content (rough estimate)
pub(super) fn estimate_diagram_size(content: &str) -> (usize, usize) {
    svg::estimate_diagram_size(content)
}

/// Calculate optimal PNG dimensions based on terminal and diagram complexity
pub(super) fn calculate_render_size(
    node_count: usize,
    edge_count: usize,
    terminal_width: Option<u16>,
) -> (f64, f64) {
    let (width, height) = svg::calculate_render_size(node_count, edge_count, terminal_width);
    if let Some(aspect) = current_render_profile().preferred_aspect_ratio() {
        let profile_height = (width / aspect as f64).clamp(300.0, DEFAULT_RENDER_HEIGHT as f64);
        (width, profile_height)
    } else {
        (width, height)
    }
}

#[cfg(feature = "renderer")]
fn svg_dimension_to_u32(value: f32) -> u32 {
    if value.is_finite() && value > 0.0 {
        value.round().clamp(1.0, u32::MAX as f32) as u32
    } else {
        1
    }
}

#[cfg(feature = "renderer")]
fn write_output_png_cached_fonts(
    svg: &str,
    output: &Path,
    render_cfg: &RenderConfig,
    theme: &Theme,
) -> anyhow::Result<()> {
    svg::write_output_png_cached_fonts(svg, output, render_cfg, theme)
}

/// Render a mermaid code block to PNG (cached)
/// Now accepts optional terminal_width for adaptive sizing
pub fn render_mermaid(content: &str) -> RenderResult {
    render_mermaid_sized(content, None)
}

/// Render with explicit terminal width for adaptive sizing
pub fn render_mermaid_sized(content: &str, terminal_width: Option<u16>) -> RenderResult {
    render_mermaid_sized_internal(content, terminal_width, true)
}

/// Render without registering the diagram in ACTIVE_DIAGRAMS.
/// Useful for internal widget visuals that should not appear in the
/// user-visible diagram pane.
pub fn render_mermaid_untracked(content: &str, terminal_width: Option<u16>) -> RenderResult {
    render_mermaid_sized_internal(content, terminal_width, false)
}

pub(super) fn render_mermaid_sized_internal(
    content: &str,
    terminal_width: Option<u16>,
    register_active: bool,
) -> RenderResult {
    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.total_requests += 1;
        state.stats.last_content_len = Some(content.len());
        state.stats.last_error = None;
        state.stats.last_parse_ms = None;
        state.stats.last_layout_ms = None;
        state.stats.last_svg_ms = None;
        state.stats.last_png_ms = None;
    }

    // Calculate content hash for caching
    let hash = hash_content(content);
    crate::remember_mermaid_source(hash, content);
    let render_profile = current_render_profile();

    // Estimate complexity for sizing
    let (node_count, edge_count) = estimate_diagram_size(content);
    #[cfg(feature = "renderer")]
    let complexity = node_count + edge_count;

    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.last_nodes = Some(node_count);
        state.stats.last_edges = Some(edge_count);
    }

    // Check complexity limits
    if node_count > MAX_NODES || edge_count > MAX_EDGES {
        let msg = format!(
            "Diagram too complex ({} nodes, {} edges). Max: {} nodes, {} edges.",
            node_count, edge_count, MAX_NODES, MAX_EDGES
        );
        if let Ok(mut state) = MERMAID_DEBUG.lock() {
            state.stats.render_errors += 1;
            state.stats.last_error = Some(msg.clone());
        }
        return RenderResult::Error(msg);
    }

    // Calculate target size
    let (target_width, target_height) =
        calculate_render_size(node_count, edge_count, terminal_width);
    let target_width_u32 = target_width as u32;
    let target_height_u32 = target_height as u32;

    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.last_target_width = Some(target_width_u32);
        state.stats.last_target_height = Some(target_height_u32);
    }

    // Check cache (memory + on-disk fallback, width-aware).
    if let Some(cached) =
        get_cached_diagram_for_profile(hash, Some(target_width_u32), render_profile)
    {
        if let Ok(mut state) = MERMAID_DEBUG.lock() {
            state.stats.cache_hits += 1;
            state.stats.last_hash = Some(format!("{:016x}", hash));
        }
        if register_active {
            // Register as active diagram (for pinned widget display)
            register_active_diagram(hash, cached.width, cached.height, None);
        }
        return RenderResult::Image {
            hash,
            path: cached.path,
            width: cached.width,
            height: cached.height,
        };
    }

    if let Ok(mut state) = MERMAID_DEBUG.lock() {
        state.stats.cache_misses += 1;
        state.stats.last_hash = Some(format!("{:016x}", hash));
    }

    #[cfg(not(feature = "renderer"))]
    {
        let msg = "Mermaid rendering is disabled in this build".to_string();
        if let Ok(mut errors) = RENDER_ERRORS.lock() {
            super::bounded_bookkeeping_insert(&mut errors, hash, msg.clone());
        }
        if let Ok(mut state) = MERMAID_DEBUG.lock() {
            state.stats.render_errors += 1;
            state.stats.last_error = Some(msg.clone());
        }
        RenderResult::Error(msg)
    }

    #[cfg(feature = "renderer")]
    {
        // Get cache path
        let png_path = {
            let cache = RENDER_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.cache_path(hash, target_width_u32, render_profile)
        };
        let png_path_clone = png_path.clone();

        let _render_guard = RENDER_WORK_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // Re-check cache after taking the render lock so a background worker that
        // just finished can satisfy this request without doing duplicate work.
        if let Some(cached) =
            get_cached_diagram_for_profile(hash, Some(target_width_u32), render_profile)
        {
            if let Ok(mut errors) = RENDER_ERRORS.lock() {
                errors.remove(&hash);
            }
            if let Ok(mut state) = MERMAID_DEBUG.lock() {
                state.stats.cache_hits += 1;
                state.stats.last_hash = Some(format!("{:016x}", hash));
            }
            if register_active {
                register_active_diagram(hash, cached.width, cached.height, None);
            }
            return RenderResult::Image {
                hash,
                path: cached.path,
                width: cached.width,
                height: cached.height,
            };
        }

        // Wrap mermaid library calls in catch_unwind for defense-in-depth. Mark
        // the panic recoverable on this thread only: swapping the process-wide
        // hook silenced every other thread's panic for the whole render.
        let content_owned = content.to_string();

        let render_start = Instant::now();
        let render_result = jcode_tui_style::catch_recoverable_panic(
            move || -> Result<RenderStageBreakdown, String> {
                // Configure theme for terminal (dark background friendly)
                let theme = terminal_theme();
                let layout_config = build_layout_config(complexity, render_profile);

                // Layout tier: parse+layout dominate render cost (~580 ms layout vs
                // ~125 ms PNG in a debug build) and are terminal-width independent,
                // so a PNG-cache miss caused by a width-bucket-crossing resize can
                // reuse the computed layout and only re-rasterize.
                let cache_key = layout_cache_key(hash, &theme, &layout_config, render_profile);
                let (layout, parse_ms, layout_ms) = if let Some(layout) =
                    layout_cache_get(&cache_key)
                {
                    (layout, 0.0, 0.0)
                } else {
                    let parse_start = Instant::now();
                    // Parse mermaid
                    let parsed =
                        parse_mermaid(&content_owned).map_err(|e| format!("Parse error: {}", e))?;
                    let parse_ms = parse_start.elapsed().as_secs_f32() * 1000.0;

                    let layout_start = Instant::now();
                    // Compute layout
                    let layout = Arc::new(compute_layout(&parsed.graph, &theme, &layout_config));
                    let layout_ms = layout_start.elapsed().as_secs_f32() * 1000.0;
                    #[cfg(test)]
                    record_layout_computation_for_test(hash);
                    layout_cache_insert(cache_key, Arc::clone(&layout));
                    (layout, parse_ms, layout_ms)
                };

                let svg_start = Instant::now();
                let output_dimensions = Some((target_width as f32, target_height as f32));
                // Render and collect size metadata. With the mmdr size API enabled this
                // comes directly from the renderer; the default compatibility path keeps
                // the old SVG retargeting behavior until the dependency is updated.
                let (svg, dimensions) =
                    render_svg_for_png(&layout, &theme, &layout_config, output_dimensions);
                let svg_ms = svg_start.elapsed().as_secs_f32() * 1000.0;

                // Convert SVG to PNG with adaptive dimensions
                let render_config = RenderConfig {
                    width: dimensions.width,
                    height: dimensions.height,
                    background: theme.background.clone(),
                };

                // Ensure parent directory exists
                if let Some(parent) = png_path_clone.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("Failed to create cache directory: {}", e))?;
                }

                let png_start = Instant::now();
                write_output_png_cached_fonts(&svg, &png_path_clone, &render_config, &theme)
                    .map_err(|e| format!("Render error: {}", e))?;
                let png_ms = png_start.elapsed().as_secs_f32() * 1000.0;

                Ok(RenderStageBreakdown {
                    parse_ms,
                    layout_ms,
                    svg_ms,
                    png_ms,
                    measured_width: svg_dimension_to_u32(dimensions.width),
                    measured_height: svg_dimension_to_u32(dimensions.height),
                    viewbox_width: svg_dimension_to_u32(dimensions.viewbox_width),
                    viewbox_height: svg_dimension_to_u32(dimensions.viewbox_height),
                })
            },
        );

        // Handle the result
        let render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
        let stage_breakdown = match render_result {
            Ok(Ok(stage_breakdown)) => {
                if let Ok(mut errors) = RENDER_ERRORS.lock() {
                    errors.remove(&hash);
                }
                if let Ok(mut state) = MERMAID_DEBUG.lock() {
                    state.stats.render_success += 1;
                    state.stats.last_render_ms = Some(render_ms);
                    state.stats.last_parse_ms = Some(stage_breakdown.parse_ms);
                    state.stats.last_layout_ms = Some(stage_breakdown.layout_ms);
                    state.stats.last_svg_ms = Some(stage_breakdown.svg_ms);
                    state.stats.last_png_ms = Some(stage_breakdown.png_ms);
                    state.stats.last_measured_width = Some(stage_breakdown.measured_width);
                    state.stats.last_measured_height = Some(stage_breakdown.measured_height);
                    state.stats.last_viewbox_width = Some(stage_breakdown.viewbox_width);
                    state.stats.last_viewbox_height = Some(stage_breakdown.viewbox_height);
                }
                stage_breakdown
            }
            Ok(Err(e)) => {
                if let Ok(mut errors) = RENDER_ERRORS.lock() {
                    super::bounded_bookkeeping_insert(&mut errors, hash, e.clone());
                }
                if let Ok(mut state) = MERMAID_DEBUG.lock() {
                    state.stats.render_errors += 1;
                    state.stats.last_render_ms = Some(render_ms);
                    state.stats.last_error = Some(e.clone());
                }
                return RenderResult::Error(e);
            }
            Err(panic_info) => {
                let msg = if let Some(s) = panic_info.downcast_ref::<&str>() {
                    s.to_string()
                } else if let Some(s) = panic_info.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "unknown panic in mermaid renderer".to_string()
                };
                if let Ok(mut errors) = RENDER_ERRORS.lock() {
                    super::bounded_bookkeeping_insert(
                        &mut errors,
                        hash,
                        format!("Renderer panic: {}", msg),
                    );
                }
                if let Ok(mut state) = MERMAID_DEBUG.lock() {
                    state.stats.render_errors += 1;
                    state.stats.last_render_ms = Some(render_ms);
                    state.stats.last_error = Some(format!("Renderer panic: {}", msg));
                }
                return RenderResult::Error(format!("Renderer panic: {}", msg));
            }
        };

        // Get actual dimensions from rendered PNG
        let (width, height) = diagram_cache::get_png_dimensions(&png_path).unwrap_or((
            stage_breakdown.measured_width,
            stage_breakdown.measured_height,
        ));

        if let Ok(mut state) = MERMAID_DEBUG.lock() {
            state.stats.last_png_width = Some(width);
            state.stats.last_png_height = Some(height);
        }

        // Cache the result
        {
            let mut cache = RENDER_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.insert(
                hash,
                render_profile,
                CachedDiagram {
                    path: png_path.clone(),
                    width,
                    height,
                },
            );
        }
        // If we re-rendered at a new size/path, force widget state to reload.
        invalidate_cached_image(hash);

        if register_active {
            // Register this diagram as active for info widget display
            register_active_diagram(hash, width, height, None);
        }

        RenderResult::Image {
            hash,
            path: png_path,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod font_prewarm_tests {
    /// The lazy prewarm must fire exactly on first mermaid detection, so a
    /// diagram-free session never loads the font DB and a diagram session
    /// warms it before the render path needs it.
    #[test]
    fn mermaid_detection_triggers_font_db_prewarm() {
        assert!(!super::is_mermaid_lang("rust"), "sanity: non-mermaid");
        // No spawn yet for non-mermaid langs (flag may already be set if
        // another test rendered a diagram first, so only assert the positive
        // path below).
        assert!(super::is_mermaid_lang("mermaid"));
        assert!(
            crate::SVG_FONT_DB_PREWARM_STARTED.get().is_some(),
            "first mermaid sighting must kick off the font-DB prewarm"
        );
    }
}
