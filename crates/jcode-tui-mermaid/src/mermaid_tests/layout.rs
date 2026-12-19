// Purpose: Check transcript aspect choices, layout reuse, pixel equality and preview promotion.
// Invariants: Use per-source layout counts and serialize assertions about shared renderer statistics.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── external: mermaid-rs-renderer [test]
// └── external: ratatui [test]
#[cfg(feature = "renderer")]
use super::render_stats_test_lock;

/// Inline-fit geometry must preserve aspect ratio, respect the row cap, and
/// return a marker-parsable placeholder that survives leading padding spans
/// (centered mode inserts one).
#[test]
fn inline_fit_geometry_and_marker_roundtrip() {
    use ratatui::style::Style;
    use ratatui::text::Span;

    // Wide image at 80 cells: width-bound, well under the cap.
    let (rows, cols) = crate::inline_fit_geometry(1600, 400, 80, crate::INLINE_DIAGRAM_MAX_ROWS);
    assert!(rows >= crate::INLINE_FIT_MIN_ROWS);
    assert!(rows < crate::INLINE_DIAGRAM_MAX_ROWS);
    assert!(cols <= 80);

    // Tall image: height-bound by the cap.
    let (tall_rows, _) = crate::inline_fit_geometry(400, 40_000, 80, 20);
    assert_eq!(tall_rows, 20);

    // Placeholder lines round-trip through the parser.
    let lines = crate::inline_image_placeholder_lines(0xabcdef, rows, cols);
    assert_eq!(lines.len(), rows as usize);
    let parsed = crate::parse_inline_image_placeholder(&lines[0]);
    assert_eq!(parsed, Some((0xabcdef, rows, cols)));

    // A leading whitespace span (centered-mode padding) must not break parsing.
    let mut padded = lines[0].clone();
    padded
        .spans
        .insert(0, Span::styled("    ", Style::default()));
    assert_eq!(
        crate::parse_inline_image_placeholder(&padded),
        Some((0xabcdef, rows, cols)),
        "padded marker line must still parse"
    );
}

/// Inline transcript renders get a terminal-friendly aspect goal derived from
/// the chat geometry, bucketed through the existing per-mille RenderProfile
/// machinery so cache keys stay coarse.
#[test]
fn inline_transcript_aspect_goal_produces_expected_bucketed_profile() {
    // Wide terminal: 120 cols x 40 rows at an 8x16 cell.
    // width_px = (120-2)*8 = 944; goal_rows = (40-4)=36 -> 36*16 = 576 px.
    // raw = 944/576 ~= 1.639 -> quantized to 1.75.
    let goal = crate::inline_transcript_aspect_goal_with_font(120, 40, Some((8, 16)));
    assert_eq!(goal, Some(1.75));

    // The goal flows through the standard profile bucketing (per-mille).
    let bucket =
        crate::with_preferred_aspect_ratio(goal, crate::current_preferred_aspect_ratio_bucket);
    assert_eq!(bucket, Some(1750));

    // Narrow terminals floor at the 4:3 sizing default instead of requesting
    // portrait renders.
    let narrow = crate::inline_transcript_aspect_goal_with_font(40, 50, Some((8, 16)));
    assert!(
        (narrow.unwrap() - 4.0 / 3.0).abs() < 1e-6,
        "narrow terminal must floor at 4:3, got {narrow:?}"
    );

    // Very wide, short terminals cap at the flatness limit.
    let flat = crate::inline_transcript_aspect_goal_with_font(500, 12, Some((8, 16)));
    assert_eq!(flat, Some(6.0));
}

/// Coarse 0.25-step quantization means one-cell resize jitter does not mint a
/// new aspect bucket (and thus does not re-render cached diagrams). Jitter can
/// still cross a step boundary occasionally, but within a step it is stable;
/// these cases sit inside one step.
#[test]
fn inline_transcript_aspect_goal_is_stable_under_resize_jitter() {
    let a = crate::inline_transcript_aspect_goal_with_font(120, 40, Some((8, 16)));
    let b = crate::inline_transcript_aspect_goal_with_font(121, 40, Some((8, 16)));
    let c = crate::inline_transcript_aspect_goal_with_font(120, 39, Some((8, 16)));
    assert_eq!(a, b, "1-col width jitter must stay in the same aspect step");
    assert_eq!(
        a, c,
        "1-row height jitter must stay in the same aspect step"
    );

    let bucket_a = crate::preferred_aspect_ratio_bucket(a);
    let bucket_b = crate::preferred_aspect_ratio_bucket(b);
    assert_eq!(bucket_a, bucket_b);
}

/// Unknown font/terminal geometry keeps today's behavior: no aspect goal.
#[test]
fn inline_transcript_aspect_goal_no_geometry_yields_none() {
    assert_eq!(
        crate::inline_transcript_aspect_goal_with_font(120, 40, None),
        None,
        "unknown font size must not invent an aspect goal"
    );
    assert_eq!(
        crate::inline_transcript_aspect_goal_with_font(0, 40, Some((8, 16))),
        None,
        "zero-width chat area must not produce a goal"
    );
    assert_eq!(
        crate::inline_transcript_aspect_goal_with_font(120, 0, Some((8, 16))),
        None,
        "zero-height chat area must not produce a goal"
    );
}

/// The transcript profile must keep an explicit pinned-pane aspect when one is
/// set (inline + pane share a single cached PNG), and only fall back to the
/// inline goal otherwise. Side-panel/pinned call sites set their own profile
/// directly and are unaffected by the inline goal.
#[test]
fn transcript_profile_keeps_pinned_pane_aspect_when_present() {
    let pane_aspect = Some(0.5);
    let combined =
        crate::transcript_preferred_aspect_ratio_with_font(pane_aspect, 120, 40, Some((8, 16)));
    assert_eq!(
        combined, pane_aspect,
        "pinned pane aspect must win over the inline goal"
    );

    let fallback = crate::transcript_preferred_aspect_ratio_with_font(None, 120, 40, Some((8, 16)));
    assert_eq!(fallback, Some(1.75), "no pane -> inline goal");

    let no_geometry = crate::transcript_preferred_aspect_ratio_with_font(None, 120, 40, None);
    assert_eq!(no_geometry, None, "no pane + no geometry -> None");
}

/// Layout is terminal-width independent: rendering the same source at two
/// terminal widths that map to different PNG width buckets must compute the
/// layout exactly once, with the second render taking the rasterize-only
/// layout-cache hit path.
#[cfg(feature = "renderer")]
#[test]
fn layout_cache_reuses_layout_across_terminal_widths() {
    let _stats_guard = render_stats_test_lock();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let content = format!(
        "flowchart TD\n    A{unique}[Start] --> B{unique}{{Check}}\n    B{unique} -->|yes| C{unique}[Fast]\n    B{unique} -->|no| D{unique}[Slow]\n    C{unique} --> E{unique}[Done]\n    D{unique} --> E{unique}"
    );
    let hash = crate::hash_content(&content);
    let hits_before = crate::debug_stats().layout_cache_hits;

    // Narrow terminal: small width bucket.
    let first = crate::render_mermaid_untracked(&content, Some(60));
    let first_width = match first {
        crate::RenderResult::Image { width, .. } => width,
        crate::RenderResult::Error(error) => panic!("first render failed: {error}"),
    };
    assert_eq!(
        crate::layout_cache::layout_computations_for_test(hash),
        1,
        "first render must compute the layout"
    );

    // Wide terminal: crosses the PNG width bucket (85% reuse threshold), so
    // the PNG cache misses but the layout tier must hit.
    let second = crate::render_mermaid_untracked(&content, Some(200));
    let second_width = match second {
        crate::RenderResult::Image { width, .. } => width,
        crate::RenderResult::Error(error) => panic!("second render failed: {error}"),
    };
    assert!(
        second_width > first_width,
        "test setup: widths must land in different buckets ({first_width} vs {second_width})"
    );
    assert_eq!(
        crate::layout_cache::layout_computations_for_test(hash),
        1,
        "bucket-crossing resize must reuse the cached layout (rasterize only)"
    );
    assert!(
        crate::debug_stats().layout_cache_hits > hits_before,
        "layout cache hit must be visible in debug stats"
    );
}

/// Different aspect profiles produce different layouts (the aspect goal feeds
/// `LayoutConfig::preferred_aspect_ratio`), so each profile is its own layout
/// cache entry: two profiles -> exactly two layout computations.
#[cfg(feature = "renderer")]
#[test]
fn layout_cache_keys_on_aspect_profile() {
    let _stats_guard = render_stats_test_lock();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let content = format!(
        "flowchart LR\n    P{unique}[Input] --> Q{unique}[Transform] --> R{unique}[Output]"
    );
    let hash = crate::hash_content(&content);

    crate::with_preferred_aspect_ratio(Some(2.0), || {
        assert!(matches!(
            crate::render_mermaid_untracked(&content, Some(80)),
            crate::RenderResult::Image { .. }
        ));
    });
    assert_eq!(crate::layout_cache::layout_computations_for_test(hash), 1);

    crate::with_preferred_aspect_ratio(Some(1.0), || {
        assert!(matches!(
            crate::render_mermaid_untracked(&content, Some(80)),
            crate::RenderResult::Image { .. }
        ));
    });
    assert_eq!(
        crate::layout_cache::layout_computations_for_test(hash),
        2,
        "a different aspect profile must re-run layout"
    );

    // Same profile again: layout tier hit, still two computations.
    crate::with_preferred_aspect_ratio(Some(2.0), || {
        assert!(matches!(
            crate::render_mermaid_untracked(&content, Some(80)),
            crate::RenderResult::Image { .. }
        ));
    });
    assert_eq!(crate::layout_cache::layout_computations_for_test(hash), 2);
}

/// A layout-cache hit must rasterize a byte-identical PNG to the uncached
/// (parse+layout) path for the same source and target size.
#[cfg(feature = "renderer")]
#[test]
fn layout_cache_hit_renders_byte_identical_png() {
    let _stats_guard = render_stats_test_lock();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let content = format!(
        "flowchart TD\n    X{unique}[Request] --> Y{unique}{{Cache?}}\n    Y{unique} -->|hit| Z{unique}[Serve]\n    Y{unique} -->|miss| W{unique}[Render]\n    W{unique} --> Z{unique}"
    );
    let hash = crate::hash_content(&content);

    let first = crate::render_mermaid_untracked(&content, Some(90));
    let first_path = match first {
        crate::RenderResult::Image { path, .. } => path,
        crate::RenderResult::Error(error) => panic!("first render failed: {error}"),
    };
    let uncached_bytes = std::fs::read(&first_path).expect("read uncached png");
    assert_eq!(crate::layout_cache::layout_computations_for_test(hash), 1);

    // Drop the PNG tier (memory entries + on-disk files) so the next render
    // must rasterize, while the layout tier stays warm.
    crate::render_files::evict_render_cache_for_test(hash);

    let second = crate::render_mermaid_untracked(&content, Some(90));
    let second_path = match second {
        crate::RenderResult::Image { path, .. } => path,
        crate::RenderResult::Error(error) => panic!("second render failed: {error}"),
    };
    assert_eq!(
        crate::layout_cache::layout_computations_for_test(hash),
        1,
        "second render must be a layout-cache hit"
    );
    let cached_bytes = std::fs::read(&second_path).expect("read cached-layout png");
    assert_eq!(
        uncached_bytes, cached_bytes,
        "layout-cache hit must produce a byte-identical PNG"
    );
}

/// LRU eviction and theme-change clearing for the layout tier, exercised
/// directly on the cache struct so the test does not need 33 real renders.
#[cfg(feature = "renderer")]
#[test]
fn layout_cache_evicts_lru_and_clears_on_theme_change() {
    use mermaid_rs_renderer::ir::DiagramKind;
    use mermaid_rs_renderer::layout::{DiagramData, Layout};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let empty_layout = || {
        Arc::new(Layout {
            kind: DiagramKind::Flowchart,
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            subgraphs: Vec::new(),
            width: 10.0,
            height: 10.0,
            diagram: DiagramData::Graph {
                state_notes: Vec::new(),
            },
        })
    };
    let key = |source_hash: u64, theme_fingerprint: u64| crate::layout_cache::LayoutCacheKey {
        source_hash,
        theme_fingerprint,
        profile: crate::RenderProfile::default(),
        layout_config_fingerprint: 7,
    };

    let mut cache = crate::layout_cache::LayoutCache::new();
    for idx in 0..crate::layout_cache::LAYOUT_CACHE_MAX as u64 {
        cache.insert(key(idx, 1), empty_layout());
    }
    assert_eq!(cache.entries.len(), crate::layout_cache::LAYOUT_CACHE_MAX);

    // Touch entry 0 so it becomes most-recently used, then overflow: entry 1
    // (now the LRU) must be evicted, entry 0 retained.
    assert!(cache.get(&key(0, 1)).is_some());
    cache.insert(
        key(crate::layout_cache::LAYOUT_CACHE_MAX as u64, 1),
        empty_layout(),
    );
    assert_eq!(cache.entries.len(), crate::layout_cache::LAYOUT_CACHE_MAX);
    assert!(
        cache.get(&key(0, 1)).is_some(),
        "recently used entry survives"
    );
    assert!(cache.get(&key(1, 1)).is_none(), "LRU entry is evicted");

    // Theme change: a lookup with a new theme fingerprint clears stale entries.
    assert!(cache.get(&key(0, 2)).is_none());
    assert_eq!(
        cache.entries.len(),
        0,
        "theme change must clear the layout cache"
    );
    cache.insert(key(0, 2), empty_layout());
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.get(&key(0, 2)).is_some());
}

#[test]
fn streaming_preview_then_final_registration_does_not_double_count() {
    // Pin the dedupe behavior between STREAMING_PREVIEW_DIAGRAM and
    // ACTIVE_DIAGRAMS when the same content hash finishes streaming and is
    // registered as a final diagram (mermaid_active.rs).
    let saved = crate::snapshot_active_diagrams();
    crate::clear_active_diagrams(); // also clears the streaming preview

    const HASH: u64 = 0xDEAD_BEEF_CAFE_0001;

    // 1. Streaming preview only: visible in the combined list, but NOT in the
    //    registered snapshot (preview is ephemeral, never persisted).
    crate::set_streaming_preview_diagram(HASH, 100, 80, None);
    let combined = crate::get_active_diagrams();
    assert_eq!(combined.len(), 1, "preview alone yields one entry");
    assert_eq!(combined[0].hash, HASH);
    assert!(
        crate::snapshot_active_diagrams().is_empty(),
        "preview must not appear in the registered ACTIVE_DIAGRAMS list"
    );
    assert_eq!(crate::active_diagram_count(), 0);

    // 2. Final registration with the SAME content hash: get_active_diagrams
    //    filters registered entries whose hash matches the live preview, so
    //    the diagram is NOT double-counted.
    crate::register_active_diagram(HASH, 200, 160, Some("final".to_string()));
    let combined = crate::get_active_diagrams();
    assert_eq!(
        combined.len(),
        1,
        "same-hash preview + registration must dedupe to one entry, got {}",
        combined.len()
    );
    assert_eq!(combined[0].hash, HASH);
    // While the preview is still live, the preview entry wins (it is pushed
    // first and the registered duplicate is filtered by hash).
    assert_eq!(
        combined[0].width, 100,
        "live preview entry shadows the registered one"
    );
    let registered = crate::snapshot_active_diagrams();
    assert_eq!(registered.len(), 1, "exactly one registered entry");
    assert_eq!(registered[0].hash, HASH);
    assert_eq!(registered[0].width, 200);
    assert_eq!(registered[0].label.as_deref(), Some("final"));

    // 3. Once the streaming preview is cleared (segment committed), only the
    //    registered final diagram remains, with its final size/label.
    crate::clear_streaming_preview_diagram();
    let combined = crate::get_active_diagrams();
    assert_eq!(combined.len(), 1);
    assert_eq!(combined[0].hash, HASH);
    assert_eq!(combined[0].width, 200);
    assert_eq!(combined[0].label.as_deref(), Some("final"));

    // 4. Control: a preview with a DIFFERENT hash is a distinct diagram and
    //    is counted separately (no over-eager dedupe).
    crate::set_streaming_preview_diagram(HASH ^ 1, 50, 40, None);
    assert_eq!(
        crate::get_active_diagrams().len(),
        2,
        "different-hash preview must not be merged with the registered diagram"
    );

    crate::clear_active_diagrams();
    crate::restore_active_diagrams(saved);
}

/// Regression: a mermaid diagram rendered under an aspect-tagged profile
/// (the transcript render path wraps `with_preferred_aspect_ratio`) must be
/// visible to the profile-agnostic draw/probe paths that run OUTSIDE that
/// aspect scope. Before the fix, `inline_image_is_materialized` only checked
/// the default profile key and `get_cached_diagram_in_memory` only checked
/// current+default profiles, so the plan-graph placeholder stayed blank
/// forever: the prewarm worker kept "succeeding" without ever making the
/// probe true.
#[test]
fn aspect_profile_cache_entry_is_visible_to_profile_agnostic_probes() {
    const HASH: u64 = 0x51AB_1E5C_AFE0_0001;
    // Insert an entry under an aspect-tagged (non-default) profile, exactly
    // like a deferred transcript render with an inline aspect goal does.
    crate::with_preferred_aspect_ratio(Some(1.333), || {
        crate::render_files::insert_render_cache_entry_for_test(
            HASH,
            std::path::PathBuf::from("/nonexistent/aspect_profile_probe.png"),
            1560,
            1170,
        );
    });

    assert!(
        crate::inline_image_is_materialized(HASH),
        "materialization probe must see the aspect-profile cache entry"
    );
    let cached = crate::render_files::get_cached_diagram_in_memory_for_test(HASH);
    assert!(
        cached.is_some(),
        "in-memory draw-path lookup must find the aspect-profile entry \
         even outside the aspect render scope"
    );

    crate::render_files::evict_render_cache_for_test(HASH);
    assert!(!crate::inline_image_is_materialized(HASH));
}
