// Purpose: Exercise cell sizing, tail wrapping, wide labels and overflow in single and multiple worker grids.
// Invariants: Include empty bodies, zero dimensions, inverted limits and hundreds of tiles on narrow screens.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_tiles/tests.rs
// ├── crates/jcode-tui-render/src/swarm_tiles.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

fn tile(name: &str, body: &[&str]) -> SwarmTile {
    SwarmTile::new(name, "running", Color::Rgb(255, 200, 100))
        .with_body(body.iter().map(|s| s.to_string()).collect())
}

#[test]
fn single_agent_uses_one_column() {
    let tiles = vec![tile("alpha", &["hello", "world"])];
    let cfg = SwarmGalleryConfig::default();
    let lines = render_swarm_gallery(&tiles, 60, &cfg, None);
    assert!(!lines.is_empty());
    // Top border present.
    let top = plain(&lines[0]);
    assert!(top.starts_with("╭─ alpha"), "got: {top}");
    assert!(top.contains("[running]"), "got: {top}");
}

#[test]
fn many_agents_form_multiple_columns() {
    let tiles: Vec<SwarmTile> = (0..4).map(|i| tile(&format!("a{i}"), &["x"])).collect();
    let shape = choose_grid(4, 100, &SwarmGalleryConfig::default()).unwrap();
    assert!(shape.cols >= 2, "expected multi-column, got {shape:?}");
    let lines = render_swarm_gallery(&tiles, 100, &SwarmGalleryConfig::default(), None);
    assert!(!lines.is_empty());
}

#[test]
fn tail_shows_most_recent_lines() {
    let body: Vec<String> = (0..20).map(|i| format!("line{i}")).collect();
    let rows = wrap_tail(&body, 20, 3);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2], "line19");
    assert_eq!(rows[0], "line17");
}

#[test]
fn overflow_emits_more_strip() {
    let tiles: Vec<SwarmTile> = (0..50).map(|i| tile(&format!("a{i}"), &["x"])).collect();
    let cfg = SwarmGalleryConfig {
        max_height: 8,
        ..Default::default()
    };
    let lines = render_swarm_gallery(&tiles, 60, &cfg, None);
    let last = plain(lines.last().unwrap());
    assert!(last.contains("more agent"), "got: {last}");
}

#[test]
fn cells_are_width_bounded() {
    let tiles: Vec<SwarmTile> = (0..3)
        .map(|i| {
            tile(
                &format!("a{i}"),
                &["a very long line that should be truncated nicely"],
            )
        })
        .collect();
    let cfg = SwarmGalleryConfig::default();
    let lines = render_swarm_gallery(&tiles, 80, &cfg, None);
    for line in &lines {
        assert!(line.width() <= 80, "line too wide: {}", plain(line));
    }
}

#[test]
fn empty_tiles_render_nothing_but_header() {
    let cfg = SwarmGalleryConfig::default();
    assert!(render_swarm_gallery(&[], 80, &cfg, None).is_empty());
    let lines = render_swarm_gallery(&[], 80, &cfg, Some(Line::from("hdr")));
    assert_eq!(lines.len(), 1);
}

#[test]
fn zero_sized_budgets_do_not_panic() {
    let tiles = vec![tile("a", &["x"])];
    for (w, h) in [(0usize, 0usize), (0, 16), (60, 0), (1, 1), (3, 3)] {
        let cfg = SwarmGalleryConfig {
            max_height: h,
            ..Default::default()
        };
        let _ = render_swarm_gallery(&tiles, w, &cfg, None);
    }
}

#[test]
fn degenerate_config_does_not_panic() {
    let tiles = vec![tile("a", &["x"])];
    // min_cell_height = 0 previously divided by zero in choose_grid.
    let cfg = SwarmGalleryConfig {
        min_cell_height: 0,
        ..Default::default()
    };
    let _ = render_swarm_gallery(&tiles, 60, &cfg, None);
    // preferred < min previously panicked in clamp().
    let cfg = SwarmGalleryConfig {
        min_cell_height: 4,
        preferred_cell_height: 3,
        ..Default::default()
    };
    let _ = render_swarm_gallery(&tiles, 60, &cfg, None);
}

#[test]
fn hundreds_of_tiles_small_terminal_stay_bounded() {
    let tiles: Vec<SwarmTile> = (0..300)
        .map(|i| tile(&format!("agent-{i}"), &["node gate-7 running", "ok"]))
        .collect();
    for width in [1usize, 5, 10, 20, 21, 40, 80] {
        for mh in [1usize, 2, 4, 8, 16] {
            let cfg = SwarmGalleryConfig {
                max_height: mh,
                ..Default::default()
            };
            let lines = render_swarm_gallery(&tiles, width, &cfg, None);
            for line in &lines {
                assert!(
                    line.width() <= width.max(1),
                    "width={width} mh={mh}: line {} wider than {width}: {:?}",
                    line.width(),
                    plain(line)
                );
            }
        }
    }
}

#[test]
fn single_tile_tiny_sizes_stay_bounded() {
    let t = SwarmTile::new("日本語のタイトル", "実行中", Color::Cyan).with_body(vec![
        "こんにちは世界こんにちは世界".to_string(),
        "🐝🐝🐝🐝🐝🐝".to_string(),
        "e\u{301}e\u{301} combining".to_string(),
    ]);
    for w in 0..24usize {
        for h in 0..8usize {
            let lines = render_single_tile(&t, w, h);
            if w < 4 || h < 3 {
                assert!(lines.is_empty(), "expected empty at {w}x{h}");
                continue;
            }
            assert_eq!(lines.len(), h, "height mismatch at {w}x{h}");
            for line in &lines {
                assert!(
                    line.width() <= w,
                    "{w}x{h}: line {} too wide: {:?}",
                    line.width(),
                    plain(line)
                );
            }
        }
    }
}

#[test]
fn wrap_tail_handles_zero_and_empty() {
    assert!(wrap_tail(&[], 10, 3).is_empty());
    assert!(wrap_tail(&["x".to_string()], 0, 3).is_empty());
    assert!(wrap_tail(&["x".to_string()], 10, 0).is_empty());
}

#[test]
fn truncate_w_handles_wide_chars() {
    assert_eq!(truncate_w("", 5), "");
    assert_eq!(truncate_w("abc", 0), "");
    // 2-column chars never split mid-glyph and result stays within budget.
    for max in 1..8usize {
        let out = truncate_w("日本語テスト", max);
        assert!(
            UnicodeWidthStr::width(out.as_str()) <= max,
            "max={max} out={out}"
        );
    }
}

fn plain(line: &Line<'static>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}
