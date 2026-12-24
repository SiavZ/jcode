// Purpose: Pack planned memory boxes into candidate column layouts and compose the selected grid into rows.
// Invariants: Place each span above the tallest occupied column it covers and keep the optional header before the grid.
// Outbound module/file tree:
// crates/jcode-tui-render/src/memory_tiles/grid.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/memory_tiles/grid.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// └── crates/jcode-tui/src/tui/ui_tests/rendering/memory_tiles.rs
use super::{MemoryTile, MemoryTilePlan, choose_memory_tile_span};
use ratatui::prelude::*;

pub fn render_memory_tiles(
    tiles: &[MemoryTile],
    total_width: usize,
    border_style: Style,
    text_style: Style,
    header_line: Option<Line<'static>>,
) -> Vec<Line<'static>> {
    if tiles.is_empty() {
        return Vec::new();
    }

    let mut all_lines: Vec<Line<'static>> = Vec::new();

    if let Some(header) = header_line {
        all_lines.push(header);
    }

    let min_box_inner = 16usize;
    let min_box_width = min_box_inner + 4;
    let gap = 2usize;
    let row_gap = 0usize;
    let usable_width = total_width.max(min_box_width);

    #[derive(Clone)]
    struct Placement {
        x: usize,
        y: usize,
        plan: MemoryTilePlan,
    }

    #[derive(Clone)]
    struct PlannedTile {
        span: usize,
        plan: MemoryTilePlan,
    }

    let max_cols = ((usable_width + gap) / (min_box_width + gap)).clamp(1, 4);
    let mut best_layout: Option<(Vec<Placement>, usize, usize)> = None;

    for column_count in 1..=max_cols {
        let column_width = (usable_width.saturating_sub((column_count - 1) * gap)) / column_count;
        if column_width < min_box_width {
            continue;
        }

        let max_span = if column_count >= 2 { 2 } else { 1 };
        let mut planned: Vec<PlannedTile> = tiles
            .iter()
            .filter_map(|tile| {
                let (plan, span) = choose_memory_tile_span(
                    tile,
                    column_width,
                    gap,
                    max_span,
                    border_style,
                    text_style,
                )?;
                Some(PlannedTile { span, plan })
            })
            .collect();

        if planned.is_empty() {
            continue;
        }

        planned.sort_by(|a, b| {
            b.plan
                .score
                .cmp(&a.plan.score)
                .then_with(|| b.span.cmp(&a.span))
                .then_with(|| b.plan.height.cmp(&a.plan.height))
                .then_with(|| b.plan.width.cmp(&a.plan.width))
        });

        let mut column_heights = vec![0usize; column_count];
        let mut placements: Vec<Placement> = Vec::with_capacity(planned.len());

        for planned_tile in planned {
            let mut best_start = 0usize;
            let mut best_y = usize::MAX;

            for start_col in 0..=column_count.saturating_sub(planned_tile.span) {
                let y = column_heights[start_col..start_col + planned_tile.span]
                    .iter()
                    .copied()
                    .max()
                    .unwrap_or(0);

                if y < best_y || (y == best_y && start_col < best_start) {
                    best_start = start_col;
                    best_y = y;
                }
            }

            let x = best_start * (column_width + gap);
            let next_height = best_y + planned_tile.plan.height + row_gap;
            for height in &mut column_heights[best_start..best_start + planned_tile.span] {
                *height = next_height;
            }

            placements.push(Placement {
                x,
                y: best_y,
                plan: planned_tile.plan,
            });
        }

        let total_height = column_heights
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_sub(row_gap);
        let imbalance = column_heights.iter().copied().max().unwrap_or(0)
            - column_heights.iter().copied().min().unwrap_or(0);
        let used_width = column_count * column_width + gap * column_count.saturating_sub(1);
        let leftover_width = usable_width.saturating_sub(used_width);

        // Vertical centering: if this column arrangement has imbalanced columns,
        // center shorter columns' tiles vertically within the available space.
        let max_col_height = *column_heights.iter().max().unwrap_or(&0);
        for (col_idx, col_height) in column_heights.iter().enumerate() {
            if *col_height < max_col_height {
                let extra = max_col_height - col_height;
                let offset = extra / 2;
                if offset > 0 {
                    for placed in placements.iter_mut() {
                        let start_col = placed.x / (column_width + gap);
                        if start_col == col_idx {
                            placed.y += offset;
                        }
                    }
                }
            }
        }

        let layout_score = total_height * 100 + imbalance * 3 + leftover_width;

        match &best_layout {
            Some((_, _, best_score)) if *best_score <= layout_score => {}
            _ => best_layout = Some((placements, total_height, layout_score)),
        }
    }

    let Some((mut placements, total_height, _)) = best_layout else {
        return all_lines;
    };

    placements.sort_by(|a, b| a.x.cmp(&b.x).then_with(|| a.y.cmp(&b.y)));

    for y in 0..total_height {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut cursor = 0usize;
        let mut row_has_content = false;
        for placed in placements
            .iter()
            .filter(|placed| y >= placed.y && y < placed.y + placed.plan.height)
        {
            if placed.x > cursor {
                spans.push(Span::raw(" ".repeat(placed.x - cursor)));
            }
            spans.extend(placed.plan.lines[y - placed.y].spans.clone());
            cursor = placed.x + placed.plan.width;
            row_has_content = true;
        }
        if row_has_content {
            if cursor < usable_width {
                spans.push(Span::raw(" ".repeat(usable_width - cursor)));
            }
            all_lines.push(Line::from(spans));
        }
    }

    all_lines
}
