// Purpose: Render one worker per row with task text, optional usage metadata and an expanded selection.
// Invariants: Keep selection visible in the row window and shed metadata to preserve task space before clipping rows.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_preview.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// └── crates/jcode-tui-render/src/swarm_gallery_tests/vertical.rs
use super::cards::hovered_detail_body;
use super::labels::{clamp_line_to_width, disp_w, truncate_label};
use super::member::*;
use jcode_tui_style::color::rgb;
use ratatui::prelude::*;

/// Minimum task-text width kept on a vertical strip row before the per-worker
/// meta tail starts dropping pieces.
const STRIP_META_MIN_BODY: usize = 24;

/// Right-side metadata for one vertical-strip row, most important first:
/// elapsed time, context usage, model + effort, output tokens, provider route.
fn strip_meta_parts(m: &GalleryMember) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(elapsed) = m.elapsed_secs {
        parts.push(format_elapsed(elapsed));
    }
    match (m.context_tokens, m.context_limit) {
        (Some(used), Some(limit)) if limit > 0 => parts.push(format!(
            "{}/{} {}%",
            format_tokens(used),
            format_tokens(limit),
            (used.saturating_mul(100) / limit).min(100)
        )),
        (Some(used), _) => parts.push(format!("{} ctx", format_tokens(used))),
        _ => {}
    }
    let model = m
        .model
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(format_model);
    let effort = m.effort.as_deref().map(str::trim).filter(|s| !s.is_empty());
    match (model, effort) {
        (Some(model), Some(effort)) => parts.push(format!("{model} {effort}")),
        (Some(model), None) => parts.push(model),
        (None, Some(effort)) => parts.push(effort.to_string()),
        (None, None) => {}
    }
    if let Some(output) = m.output_tokens {
        parts.push(format!("↓{}", format_tokens(output)));
    }
    if let Some(route) = format_route(m.provider.as_deref(), m.auth_method.as_deref()) {
        parts.push(route);
    }
    parts
}

/// Compact token count: 523, 12.4k, 355k, 1.0M.
fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 100_000 {
        format!("{}k", tokens / 1_000)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Render the vertical swarm strip shown directly above the status line: one
/// agent per row, capped to `max_rows` agent lines with a `+N more` overflow
/// marker on the last row.
///
/// Each row is `<icon> <status glyph> · <task>` with a right-aligned todo
/// counter when present. The worker icon occupies the left-edge slot;
/// the header tally (`M/N active`) and the enter hint live on the first row's
/// right side, mirroring the horizontal strip.
///
/// - Unfocused: up to `max_rows` agent rows.
/// - Focused: an accordion. The selected agent's row gains a `▸` marker and
///   its full icon+name, and its live transcript tail + todos expand in place
///   directly beneath its row; a keybinding hint line closes the strip. All
///   bounded by `max_height` total lines.
///
/// ```text
/// 🦊 ⠙ · wire the auth flow 3/9               2/3 active · alt+n controls
/// 🐝 ▸ ⠹ · audit the webhook path
///    │ checking the signing secret path
///    │ ▸ verify replay protection
/// 🐅 ✓ · support/contact page
///    alt+↑/↓ select · alt+o open · alt+shift+p prompt · esc exit
/// ```
#[allow(clippy::too_many_arguments)]
pub fn render_swarm_strip_vertical(
    members: &[GalleryMember],
    selected: usize,
    focused: bool,
    hints: &[SwarmStripHint],
    enter_hint: Option<&str>,
    spinner_frame: usize,
    width: usize,
    max_rows: usize,
    max_height: usize,
) -> Vec<Line<'static>> {
    if members.is_empty() || width < 8 || max_rows == 0 {
        return Vec::new();
    }
    let ordered = sort_members_for_display(members);
    let selected = selected.min(ordered.len().saturating_sub(1));
    let active = members
        .iter()
        .filter(|m| is_active_status(&m.status))
        .count();

    // Row budget: reserve one row for "+N more" when not everything fits.
    let shown = if ordered.len() <= max_rows {
        ordered.len()
    } else {
        max_rows.saturating_sub(1).max(1)
    };
    let hidden = ordered.len() - shown;

    // Keep the selected agent visible: window the list around the selection.
    let start = if selected >= shown {
        selected + 1 - shown
    } else {
        0
    };

    // ---- First-row right tail: "M/N active" plus the controls hint. ----
    let tally = format!("{active}/{} active", members.len());
    let tally_w = disp_w(&tally);
    let hint_text = if focused { None } else { enter_hint };
    let hint_sep = " · ";
    let gap = 2usize;
    let hint_w = hint_text.map(|h| disp_w(h) + disp_w(hint_sep)).unwrap_or(0);

    const LEAD: &str = "🐝 ";
    const INDENT: &str = "   ";

    let mut out: Vec<Line<'static>> = Vec::new();
    // Where the selected agent's row landed in `out` (focused accordion).
    let mut selected_row_at: Option<usize> = None;
    for (row, m) in ordered.iter().enumerate().skip(start).take(shown) {
        let first = out.is_empty();
        let is_sel = row == selected;
        let color = status_accent(&m.status);
        let glyph = status_glyph(&m.status, spinner_frame);
        let todo = m.todo.map(|(done, total)| format!("{done}/{total}"));

        let icon = m.icon.as_deref().filter(|icon| !icon.is_empty());
        let row_lead = icon.map(|icon| format!("{icon} ")).unwrap_or_else(|| {
            if first {
                LEAD.to_string()
            } else {
                INDENT.to_string()
            }
        });
        let lead_w = disp_w(&row_lead);
        let mut spans: Vec<Span<'static>> = vec![Span::styled(
            row_lead,
            Style::default().fg(rgb(255, 200, 100)),
        )];

        // Right tail only on the first row; degrade by dropping hint first.
        let (row_tail_w, show_hint) = if first {
            if lead_w + gap + tally_w + hint_w + 16 <= width && hint_w > 0 {
                (tally_w + hint_w, true)
            } else if lead_w + gap + tally_w + 12 <= width {
                (tally_w, false)
            } else {
                (0, false)
            }
        } else {
            (0, false)
        };

        let body_budget = width
            .saturating_sub(lead_w)
            .saturating_sub(if row_tail_w > 0 { row_tail_w + gap } else { 0 });

        // Per-worker status tail, mirroring the main status line: route,
        // model + effort, elapsed. Pieces drop (least important first) so the
        // task text keeps at least STRIP_META_MIN_BODY cells.
        let mut meta_parts = strip_meta_parts(m);
        let mut meta = meta_parts.join(" · ");
        while !meta_parts.is_empty()
            && body_budget.saturating_sub(disp_w(&meta) + gap) < STRIP_META_MIN_BODY
        {
            meta_parts.pop();
            meta = meta_parts.join(" · ");
        }
        let meta_w = if meta.is_empty() {
            0
        } else {
            disp_w(&meta) + gap
        };
        let body_budget = body_budget.saturating_sub(meta_w);

        // Expanded workers use the full-width information card header approved
        // for the inline swarm view. Compact rows retain the older chip layout.
        if focused && is_sel && !m.todo_items.is_empty() {
            let left = format!("{} ", m.label);
            spans.push(Span::styled(
                left.clone(),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));

            let mut metadata = vec![format!(
                "{} {}",
                status_glyph(&m.status, spinner_frame),
                card_status_label(&m.status)
            )];
            if let Some((done, total)) = m.todo {
                metadata.push(format!("Todo {done}/{total}"));
            }
            if let Some(elapsed) = m.elapsed_secs {
                metadata.push(format_elapsed(elapsed));
            }
            if let Some(model) = m.model.as_deref().filter(|model| !model.trim().is_empty()) {
                metadata.push(format_model(model));
            }

            let mut tail = metadata.join(" · ");
            while metadata.len() > 1 && lead_w + disp_w(&left) + gap + disp_w(&tail) > width {
                metadata.pop();
                tail = metadata.join(" · ");
            }
            let consumed = lead_w + disp_w(&left);
            if consumed + gap + disp_w(&tail) <= width {
                spans.push(Span::raw(" ".repeat(width - consumed - disp_w(&tail))));
                spans.push(Span::styled(tail, Style::default().fg(rgb(150, 150, 160))));
            }
            if is_sel {
                selected_row_at = Some(out.len());
            }
            out.push(Line::from(spans));
            continue;
        }

        // <glyph> [icon ]<name>[ · task][ done/total]
        let mut style = Style::default().fg(color);
        if is_sel && focused {
            style = style.add_modifier(Modifier::BOLD);
        }
        // The worker icon occupies the left-edge slot before the spinner.
        // Only workers without an icon need a textual identity in the body.
        let ident = if icon.is_some() {
            String::new()
        } else {
            m.label.clone()
        };
        let marker = if focused {
            if is_sel { "▸ " } else { "  " }
        } else {
            ""
        };
        let head = if ident.is_empty() {
            format!("{marker}{glyph}")
        } else {
            format!("{marker}{glyph} {ident}")
        };
        let head_w = disp_w(&head);
        let todo_w = todo.as_ref().map(|t| disp_w(t) + 1).unwrap_or(0);
        let mut used = head_w;
        spans.push(Span::styled(head, style));

        // Prefer a running tool's intent, then the active todo, then the assignment.
        let activity = if is_active_status(&m.status) {
            m.todo_items
                .iter()
                .find(|t| t.status == "in_progress")
                .map(|todo| {
                    todo.tool_intents
                        .iter()
                        .rev()
                        .find(|tool| tool.status == "running" && !tool.intent.trim().is_empty())
                        .map_or(todo.content.as_str(), |tool| tool.intent.as_str())
                })
                .filter(|t| !t.trim().is_empty())
        } else {
            None
        }
        .or(m.task.as_deref());
        if let Some(task) = activity.filter(|t| !t.trim().is_empty()) {
            let avail = body_budget.saturating_sub(used + todo_w + disp_w(" · "));
            if avail >= CHIP_TASK_MIN_W {
                let label = truncate_label(task, avail);
                used += disp_w(" · ") + disp_w(&label);
                spans.push(Span::styled(
                    format!(" · {label}"),
                    Style::default().fg(rgb(150, 150, 160)),
                ));
            }
        }
        if let Some(todo) = &todo
            && used + todo_w <= body_budget
        {
            used += todo_w;
            spans.push(Span::styled(
                format!(" {todo}"),
                Style::default().fg(rgb(130, 130, 140)),
            ));
        }

        // ---- Right-align the per-worker meta (and first-row tail) ----
        if !meta.is_empty() {
            let tail_w = if row_tail_w > 0 { row_tail_w + gap } else { 0 };
            let consumed = lead_w + used;
            if consumed + meta_w + tail_w <= width {
                let pad = width - consumed - tail_w - disp_w(&meta);
                spans.push(Span::raw(" ".repeat(pad)));
                spans.push(Span::styled(
                    meta.clone(),
                    Style::default().fg(rgb(120, 120, 135)),
                ));
                used += pad + disp_w(&meta);
            }
        }
        if row_tail_w > 0 {
            let consumed = lead_w + used;
            if consumed + row_tail_w <= width {
                let pad = width - consumed - row_tail_w;
                spans.push(Span::raw(" ".repeat(pad)));
                spans.push(Span::styled(
                    tally.clone(),
                    Style::default().fg(if active > 0 {
                        rgb(255, 200, 100)
                    } else {
                        rgb(120, 120, 130)
                    }),
                ));
                if show_hint && let Some(hint) = hint_text {
                    spans.push(Span::styled(
                        hint_sep.to_string(),
                        Style::default().fg(rgb(80, 80, 90)),
                    ));
                    spans.push(Span::styled(
                        hint.to_string(),
                        Style::default().fg(rgb(110, 130, 170)),
                    ));
                }
            }
        }
        if is_sel {
            selected_row_at = Some(out.len());
        }
        out.push(Line::from(spans));
    }

    if hidden > 0 {
        out.push(Line::from(vec![
            Span::raw(INDENT),
            Span::styled(
                format!("+{hidden} more"),
                Style::default().fg(rgb(140, 140, 150)),
            ),
        ]));
    }

    // ---- Accordion detail under the selected row ----
    // Expanded details belong to the explicitly focused control surface. The
    // always-visible live card is rendered in chat beneath the spawning tool
    // call, so the persistent status strip stays compact.
    if focused {
        let hint_rows = usize::from(focused && !hints.is_empty());
        let detail_budget = max_height.saturating_sub(out.len() + hint_rows);
        if let (Some(m), Some(at)) = (ordered.get(selected), selected_row_at)
            && detail_budget >= 1
        {
            // Insert directly beneath the selected row so the list expands in
            // place (accordion) instead of jumping to a detached pane below.
            let detail = hovered_detail_body(m, Some(spinner_frame), width, detail_budget, true);
            for (i, line) in detail.into_iter().enumerate() {
                out.insert(at + 1 + i, line);
            }
        }
        if focused && !hints.is_empty() {
            let mut hint_spans: Vec<Span<'static>> = vec![Span::raw(INDENT)];
            for (i, h) in hints.iter().enumerate() {
                if i > 0 {
                    hint_spans.push(Span::styled(" · ", Style::default().fg(rgb(80, 80, 90))));
                }
                hint_spans.push(Span::styled(
                    h.key.clone(),
                    Style::default().fg(rgb(150, 170, 210)),
                ));
                hint_spans.push(Span::raw(" "));
                hint_spans.push(Span::styled(
                    h.label.clone(),
                    Style::default().fg(rgb(120, 120, 130)),
                ));
            }
            out.push(Line::from(hint_spans));
        }
    }

    for line in &mut out {
        clamp_line_to_width(line, width);
    }
    out
}
