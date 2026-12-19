// Purpose: Window a narrow agent list around selection and draw an optional plan progress row below the compact tally.
// Invariants: Clamp the dock to its height budget, skip metadata in worker tails and omit the progress row without space or a plan.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_preview.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_dock_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// └── crates/jcode-tui-render/tests/swarm_gallery_fuzz_audit.rs
use super::labels::{clamp_line_to_width, disp_w, truncate_label};
use super::member::*;
use jcode_tui_style::color::rgb;
use ratatui::prelude::*;

/// Render the swarm dock: a narrow, vertical agent list sized for the
/// info-widget margins (~20-38 inner columns).
///
/// Layout (all lines bounded to `width`, at most `max_height` lines):
/// ```text
/// 🐝 2/4 active · plan 3/7 · ⚠1
/// ▸ ★ coordinator      ⠋ 4/9
///   │ ⚙ bash cargo build 47s
///   │ carving gallery band
///   researcher         ⠙ 2/5
///   reviewer           ✓
///   +2 more
///   j/k · enter · esc
/// ```
///
/// The selected agent (clamped into range) gets a short live tail from its
/// `body` directly beneath its row: up to 2 lines, or 4 when `focused`. When
/// not all agents fit, the list windows around the selection and a `+N more`
/// line reports the rest. The hint line appears only when `focused`.
pub fn render_swarm_dock(
    members: &[GalleryMember],
    selected: usize,
    focused: bool,
    plan: Option<(u32, u32)>,
    spinner_frame: usize,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() || width < 12 || max_height < 2 {
        return Vec::new();
    }
    let ordered = sort_members_for_display(members);
    let selected = selected.min(ordered.len() - 1);
    let active = members
        .iter()
        .filter(|m| is_active_status(&m.status))
        .count();
    let attention = members
        .iter()
        .filter(|m| {
            matches!(
                m.status.as_str(),
                "blocked" | "failed" | "crashed" | "waiting_network"
            )
        })
        .count();

    let mut out: Vec<Line<'static>> = Vec::new();
    out.push(dock_header(members.len(), active, attention, plan, width));

    // ---- Line budget: header (emitted) + rows + selected tail + hints ----
    let hint_rows = usize::from(focused);
    let budget = max_height.saturating_sub(1 + hint_rows);
    let n = ordered.len();
    let tail_want = if focused { 4 } else { 2 };
    // Prefer listing every agent; leftover lines become the selected tail.
    // When agents alone overflow, window around the selection and spend one
    // line on the "+N more" marker.
    let (list_rows, tail_rows) = if n <= budget {
        (n, budget.saturating_sub(n).min(tail_want))
    } else {
        (budget.saturating_sub(1).max(1), 0)
    };
    let hidden = n.saturating_sub(list_rows);
    let first = if selected >= list_rows {
        selected + 1 - list_rows
    } else {
        0
    };

    let tail_lines = if tail_rows > 0 {
        dock_tail_lines(ordered[selected], width, tail_rows)
    } else {
        Vec::new()
    };

    for (idx, member) in ordered.iter().enumerate().skip(first).take(list_rows) {
        let is_sel = idx == selected;
        out.push(dock_row(member, is_sel, focused, spinner_frame, width));
        if is_sel {
            out.extend(tail_lines.iter().cloned());
        }
    }
    if hidden > 0 {
        out.push(Line::from(Span::styled(
            format!("  +{hidden} more"),
            Style::default().fg(rgb(130, 130, 140)),
        )));
    }

    if focused {
        out.push(Line::from(vec![
            Span::styled("  j/k", Style::default().fg(rgb(150, 170, 210))),
            Span::styled(" · ", Style::default().fg(rgb(80, 80, 90))),
            Span::styled("enter", Style::default().fg(rgb(150, 170, 210))),
            Span::styled(" · ", Style::default().fg(rgb(80, 80, 90))),
            Span::styled("esc", Style::default().fg(rgb(150, 170, 210))),
        ]));
    }

    // Hard bounds: never exceed the height budget (tiny budgets can otherwise
    // overflow via the header + marker + hint fixed rows) or the width.
    out.truncate(max_height);
    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

/// Render the compact swarm summary: at most two lines for the info-widget
/// margins.
///
/// ```text
/// 🐝 2/4 agents · nodes 5/12 · ⚠1
/// ▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁   (green done · yellow running · dim rest)
/// ```
///
/// Line 1 tallies active/total agents, then (width permitting, dropped
/// right-to-left) done/total task-graph nodes and an attention count. Line 2
/// is the plan progress bar: green cells are done nodes, yellow cells are
/// running nodes, dim cells are the remainder. The bar is omitted when there
/// is no plan or `max_height` < 2.
pub fn render_swarm_compact(
    members: &[GalleryMember],
    plan: Option<(u32, u32, u32)>,
    width: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() || width < 8 || max_height == 0 {
        return Vec::new();
    }
    let active = members
        .iter()
        .filter(|m| is_active_status(&m.status))
        .count();
    let attention = members
        .iter()
        .filter(|m| {
            matches!(
                m.status.as_str(),
                "blocked" | "failed" | "crashed" | "waiting_network"
            )
        })
        .count();

    let sep_style = Style::default().fg(rgb(80, 80, 90));
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100))),
        Span::styled(
            format!("{active}/{} agents", members.len()),
            Style::default().fg(if active > 0 {
                rgb(255, 200, 100)
            } else {
                rgb(120, 120, 130)
            }),
        ),
    ];
    let mut used: usize = spans.iter().map(|s| disp_w(&s.content)).sum();
    if let Some((done, _running, total)) = plan {
        let text = format!("nodes {done}/{total}");
        if used + 3 + disp_w(&text) <= width {
            used += 3 + disp_w(&text);
            spans.push(Span::styled(" · ", sep_style));
            spans.push(Span::styled(text, Style::default().fg(rgb(160, 160, 170))));
        }
    }
    if attention > 0 {
        let text = format!("⚠{attention}");
        if used + 3 + disp_w(&text) <= width {
            spans.push(Span::styled(" · ", sep_style));
            spans.push(Span::styled(text, Style::default().fg(rgb(255, 170, 80))));
        }
    }
    let mut out = vec![Line::from(spans)];

    if let Some((done, running, total)) = plan
        && total > 0
        && max_height >= 2
    {
        out.push(plan_progress_bar(done, running, total, width));
    }

    out.truncate(max_height);
    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}

/// The compact widget's plan bar: green = done, yellow = running, dim = the
/// rest. Rendered as a low-profile underline (▁) rather than full-height
/// blocks. Non-empty classes always get at least one cell so tiny progress is
/// visible, and the bar never exceeds `width` cells.
fn plan_progress_bar(done: u32, running: u32, total: u32, width: usize) -> Line<'static> {
    const CELL: &str = "▁";
    let cells = width.max(1);
    let total = total.max(1) as usize;
    let done = (done as usize).min(total);
    let running = (running as usize).min(total - done);

    let mut done_w = done * cells / total;
    if done > 0 {
        done_w = done_w.clamp(1, cells);
    }
    let mut running_w = ((done + running) * cells / total).saturating_sub(done_w);
    if running > 0 {
        running_w = running_w.clamp(1, cells - done_w);
    }
    let empty_w = cells - done_w - running_w;

    let mut spans: Vec<Span<'static>> = Vec::new();
    if done_w > 0 {
        spans.push(Span::styled(
            CELL.repeat(done_w),
            Style::default().fg(rgb(100, 200, 100)),
        ));
    }
    if running_w > 0 {
        spans.push(Span::styled(
            CELL.repeat(running_w),
            Style::default().fg(rgb(255, 200, 100)),
        ));
    }
    if empty_w > 0 {
        spans.push(Span::styled(
            CELL.repeat(empty_w),
            Style::default().fg(rgb(60, 60, 70)),
        ));
    }
    Line::from(spans)
}

/// Dock header: bee + active tally, then plan progress and attention count,
/// dropped right-to-left when the width is too tight.
fn dock_header(
    total: usize,
    active: usize,
    attention: usize,
    plan: Option<(u32, u32)>,
    width: usize,
) -> Line<'static> {
    let sep_style = Style::default().fg(rgb(80, 80, 90));
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100))),
        Span::styled(
            format!("{active}/{total} active"),
            Style::default().fg(if active > 0 {
                rgb(255, 200, 100)
            } else {
                rgb(120, 120, 130)
            }),
        ),
    ];
    let mut used: usize = spans.iter().map(|s| disp_w(&s.content)).sum();
    if let Some((done, total)) = plan {
        let text = format!("plan {done}/{total}");
        if used + 3 + disp_w(&text) <= width {
            used += 3 + disp_w(&text);
            spans.push(Span::styled(" · ", sep_style));
            spans.push(Span::styled(text, Style::default().fg(rgb(160, 160, 170))));
        }
    }
    if attention > 0 {
        let text = format!("⚠{attention}");
        if used + 3 + disp_w(&text) <= width {
            spans.push(Span::styled(" · ", sep_style));
            spans.push(Span::styled(text, Style::default().fg(rgb(255, 170, 80))));
        }
    }
    Line::from(spans)
}

/// One dock row: selection marker, optional role glyph, label, then a
/// right-aligned status glyph and optional todo counter.
fn dock_row(
    member: &GalleryMember,
    selected: bool,
    focused: bool,
    spinner_frame: usize,
    width: usize,
) -> Line<'static> {
    let accent = status_accent(&member.status);
    let marker = if selected { "▸ " } else { "  " };
    let glyph = role_glyph(member.role.as_deref());
    let glyph_width = glyph.map_or(0, |g| disp_w(g) + 1);
    let status = status_glyph(&member.status, spinner_frame);
    let todo = member.todo.map(|(d, t)| format!(" {d}/{t}"));

    let right_w = disp_w(status) + todo.as_ref().map(|t| disp_w(t)).unwrap_or(0);
    let fixed = 2 + glyph_width + 1 + right_w;
    let label = truncate_label(&member.label, width.saturating_sub(fixed).max(4));
    let filler = width
        .saturating_sub(2 + glyph_width + disp_w(&label) + right_w)
        .max(1);

    let mut label_style = Style::default().fg(if selected {
        rgb(235, 235, 245)
    } else {
        rgb(170, 170, 180)
    });
    if selected && focused {
        label_style = label_style.add_modifier(Modifier::BOLD);
    }
    let mut spans = vec![Span::styled(
        marker.to_string(),
        Style::default().fg(if selected { accent } else { rgb(90, 90, 100) }),
    )];
    if let Some(glyph) = glyph {
        spans.push(Span::styled(
            format!("{glyph} "),
            Style::default().fg(accent),
        ));
    }
    spans.push(Span::styled(label, label_style));
    spans.push(Span::raw(" ".repeat(filler)));
    spans.push(Span::styled(
        status.to_string(),
        Style::default().fg(accent),
    ));
    if let Some(todo) = todo {
        spans.push(Span::styled(todo, Style::default().fg(rgb(130, 130, 140))));
    }
    Line::from(spans)
}

/// The selected agent's live tail: the last `rows` non-meta body lines,
/// dim, behind a `│` gutter.
fn dock_tail_lines(member: &GalleryMember, width: usize, rows: usize) -> Vec<Line<'static>> {
    let text_budget = width.saturating_sub(4);
    member
        .body
        .iter()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('·'))
        .rev()
        .take(rows)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|l| {
            Line::from(vec![
                Span::styled("  │ ", Style::default().fg(rgb(80, 80, 90))),
                Span::styled(
                    truncate_label(l, text_budget),
                    Style::default().fg(rgb(160, 160, 170)),
                ),
            ])
        })
        .collect()
}
