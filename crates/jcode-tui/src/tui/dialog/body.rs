// Purpose: Compose styled headings, details, task output and a scrollable window of choices.
// Invariants: Count terminal cells, reserve room for continuation markers and keep focused text input visible.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog_mcp.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// └── crates/jcode-tui/src/tui/dialog_rendering.rs
use super::*;

impl Dialog {
    /// The dialog body (title through notes), fitted to `budget` rows: a long
    /// list shows a window around the selection with `↑ N more` / `↓ N more`
    /// markers, like Claude Code.
    pub(super) fn body_lines(
        &self,
        view: &View,
        width: usize,
        budget: usize,
    ) -> Vec<Line<'static>> {
        let dim = Style::default().fg(dim_color());
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let visible = view.visible();
        let mut head: Vec<Line<'static>> = Vec::new();

        // Title and subtitle.
        let title_style = Style::default()
            .fg(accent_color())
            .add_modifier(Modifier::BOLD);
        let mut title_spans = vec![Span::styled(view.title.clone(), title_style)];
        for tag in &view.title_tags {
            title_spans.push(Span::raw(" "));
            title_spans.push(tag.clone());
        }
        head.push(Line::from(title_spans));
        let mut subtitle = view.subtitle.clone();
        if view.route == Route::Skills
            && let Some(skills) = self.skills.as_ref()
        {
            let total = skills.rows.len();
            let plural = if total == 1 { "" } else { "s" };
            subtitle = if view.filter.is_empty() {
                format!("{total} skill{plural}")
            } else {
                format!("{}/{total} skill{plural}", visible.len())
            };
            if skills.sort_by_tokens {
                subtitle.push_str(" · sorted by tokens");
            }
            subtitle.push_str(if visible.is_empty() {
                " · / to search, Esc to close"
            } else {
                " · enter/space to cycle, / to search, t to sort, Esc to close"
            });
        }
        if !subtitle.is_empty() {
            head.push(Line::from(Span::styled(subtitle, dim)));
        }
        if let Some(status) = &self.status {
            for chunk in wrap(status, width) {
                head.push(Line::from(Span::styled(
                    chunk,
                    Style::default().fg(Tone::Warning.color()),
                )));
            }
        }
        if view.searchable {
            let border = Style::default().add_modifier(Modifier::DIM);
            let inner = width.saturating_sub(4).max(4);
            let (text, style) = if view.filter.is_empty() {
                let placeholder = if matches!(view.route, Route::RewindList) {
                    "⌕ Search messages…"
                } else {
                    "⌕ Search skills…"
                };
                (placeholder.to_string(), dim)
            } else {
                (format!("⌕ {}", view.filter), Style::default())
            };
            let pad = inner.saturating_sub(text.width());
            head.push(Line::from(Span::styled(
                format!("╭{}╮", "─".repeat(inner + 2)),
                border,
            )));
            head.push(Line::from(vec![
                Span::styled("│ ", border),
                Span::styled(text, style),
                Span::raw(" ".repeat(pad)),
                Span::styled(" │", border),
            ]));
            head.push(Line::from(Span::styled(
                format!("╰{}╯", "─".repeat(inner + 2)),
                border,
            )));
        }

        // Info rows: values aligned in one column (Claude Code pads labels to
        // the widest one plus two spaces). `inline_info` rows follow, unpadded.
        let mut detail: Vec<Line<'static>> = Vec::new();
        let info_width = view
            .info
            .iter()
            .map(|(label, _)| label.width() + 1)
            .max()
            .unwrap_or(0)
            + 2;
        // A task's status and command stay one row each, truncated.
        let single_row = matches!(
            view.route,
            Route::TaskShell(_) | Route::TaskAgent(_) | Route::TaskProvider(_)
        );
        for (label, value) in &view.info {
            let prefix = format!("{label}:");
            let prefix = format!("{prefix:<info_width$}");
            let value_width = width.saturating_sub(prefix.width()).max(10);
            let chunks = if single_row {
                vec![value.clone()]
            } else {
                wrap(value, value_width)
            };
            for (index, chunk) in chunks.into_iter().enumerate() {
                let head_span = if index == 0 {
                    Span::styled(prefix.clone(), bold)
                } else {
                    Span::raw(" ".repeat(prefix.width()))
                };
                let mut spans = vec![head_span];
                match tone_prefix(&chunk).filter(|_| index == 0) {
                    Some(tone) => {
                        let glyph = tone.glyph();
                        spans.push(Span::styled(
                            format!("{glyph} "),
                            Style::default().fg(tone.color()),
                        ));
                        spans.push(Span::raw(chunk[glyph.len()..].trim_start().to_string()));
                    }
                    None if label == "Status" => spans.push(Span::raw(chunk)),
                    None => spans.push(Span::styled(chunk, dim)),
                }
                let line = Line::from(spans);
                detail.push(if single_row {
                    jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, width)
                } else {
                    line
                });
            }
        }
        for (label, value) in &view.inline_info {
            detail.push(Line::from(vec![
                Span::styled(format!("{label}: "), bold),
                Span::styled(
                    value.clone(),
                    if label == "Capabilities" {
                        Style::default()
                    } else {
                        dim
                    },
                ),
            ]));
        }
        for paragraph in view.body.iter().skip(view.body_scroll) {
            if let Some(heading) = paragraph.strip_prefix("## ") {
                if !detail.is_empty() {
                    detail.push(Line::from(""));
                }
                detail.push(Line::from(Span::styled(heading.to_string(), bold)));
                continue;
            }
            if let Some(param) = paragraph.strip_prefix("  ● ") {
                detail.extend(param_lines(param, width));
                continue;
            }
            for chunk in wrap(paragraph, width) {
                detail.push(Line::from(Span::raw(chunk)));
            }
        }
        if let Some((title, lines, empty)) = &view.boxed {
            if !detail.is_empty() {
                detail.push(Line::from(""));
            }
            detail.push(Line::from(Span::styled(title.clone(), bold)));
            if lines.is_empty() {
                detail.push(jcode_tui_render::truncate_line_with_ellipsis_to_width(
                    &Line::from(Span::styled(empty.clone(), dim)),
                    width,
                ));
            } else {
                let inner = width.saturating_sub(4).max(4);
                detail.push(Line::from(Span::styled(
                    format!("╭{}╮", "─".repeat(inner + 2)),
                    dim,
                )));
                for text in lines {
                    let text = jcode_tui_render::truncate_line_with_ellipsis_to_width(
                        &Line::from(text.clone()),
                        inner,
                    );
                    let pad = inner.saturating_sub(text.width());
                    let mut spans = vec![Span::styled("│ ", dim)];
                    spans.extend(text.spans);
                    spans.push(Span::raw(" ".repeat(pad)));
                    spans.push(Span::styled(" │", dim));
                    detail.push(Line::from(spans));
                }
                detail.push(Line::from(Span::styled(
                    format!("╰{}╯", "─".repeat(inner + 2)),
                    dim,
                )));
            }
        }

        let mut footer: Vec<Line<'static>> = Vec::new();
        for note in &view.notes {
            for chunk in wrap(note, width) {
                footer.push(Line::from(Span::styled(chunk, dim)));
            }
        }

        // List rows (group headings, items, spacers), with the line index of
        // each item so the window can follow the selection.
        let mut rows: Vec<Line<'static>> = Vec::new();
        let mut item_rows: Vec<usize> = Vec::new();
        if view.items.is_empty() && !view.empty.is_empty() && self.status.is_none() {
            for chunk in wrap(&view.empty, width) {
                rows.push(Line::from(Span::styled(chunk, dim)));
            }
        } else if visible.is_empty() && !view.filter.is_empty() {
            rows.push(Line::from(Span::styled(
                format!("No matches for \"{}\"", view.filter),
                dim,
            )));
        }
        // Claude Code's row grid: the name column is as wide as the longest
        // name among rows that have facts (capped at 50), across the whole
        // list, then a 3-space gap and the facts, dim.
        let label_width = view
            .items
            .iter()
            .filter(|item| item.meta.iter().any(|m| !m.is_empty()))
            .map(|item| item.label.width())
            .max()
            .unwrap_or(0)
            .min(50)
            .min(width / 2)
            + if view.numbered { 3 } else { 0 };
        let mut last_group: Option<&str> = None;
        for (position, &index) in visible.iter().enumerate() {
            let item = &view.items[index];
            if let Some(group) = item.group.as_deref()
                && last_group != Some(group)
            {
                if last_group.is_some() {
                    rows.push(Line::from(""));
                }
                let mut spans = vec![Span::raw("  ")];
                match group.split_once(" (") {
                    Some((label, path)) => {
                        spans.push(Span::styled(label.to_string(), bold));
                        spans.push(Span::styled(format!(" ({path}"), dim));
                    }
                    None => spans.push(Span::styled(group.to_string(), bold)),
                }
                rows.push(Line::from(spans));
                last_group = Some(group);
            }
            let is_selected = position == view.selected;
            item_rows.push(rows.len());
            let accent = Style::default().fg(accent_color());
            let mut spans = vec![Span::styled(if is_selected { "❯ " } else { "  " }, accent)];
            if let Some(tone) = item.icon {
                spans.push(Span::styled(
                    format!("{} ", tone.glyph()),
                    Style::default().fg(tone.color()),
                ));
            }
            let mut label_used = 0;
            if view.numbered {
                let number = format!("{}. ", position + 1);
                label_used += number.width();
                spans.push(Span::styled(number, dim));
            }
            let meta: Vec<&str> = item
                .meta
                .iter()
                .map(String::as_str)
                .filter(|m| !m.is_empty())
                .collect();
            let meta_text = meta.join(" · ");
            // Task rows keep their meta (elapsed time) right-aligned, so the
            // label gives way when the row is too narrow.
            let right_aligned = view.route == Route::Tasks;
            let label = if view.tail_item == Some(index) {
                let used = 2 + label_used + item.icon.map_or(0, |_| 2);
                keep_tail(&item.label, width.saturating_sub(used))
            } else if right_aligned {
                let used = 2 + label_used + item.icon.map_or(0, |_| 2) + meta_text.width() + 1;
                jcode_tui_render::truncate_line_with_ellipsis_to_width(
                    &Line::from(item.label.clone()),
                    width.saturating_sub(used),
                )
                .to_string()
            } else {
                item.label.clone()
            };
            label_used += label.width();
            spans.push(Span::styled(
                label,
                if is_selected {
                    accent
                } else {
                    Style::default()
                },
            ));
            if !meta.is_empty() {
                let pad = if right_aligned {
                    let used = 2 + label_used + item.icon.map_or(0, |_| 2);
                    width.saturating_sub(used + meta_text.width()).max(1)
                } else {
                    label_width.saturating_sub(label_used) + 3
                };
                spans.push(Span::raw(" ".repeat(pad)));
                spans.push(Span::styled(meta_text, dim));
            }
            rows.push(Line::from(spans));
        }

        // Assemble with Claude Code's spacing: a blank line between the
        // header, the details, the list and the notes.
        let mut out = head;
        let has_detail = !detail.is_empty();
        if has_detail {
            out.push(Line::from(""));
            out.extend(detail);
        }
        let fixed_after = if footer.is_empty() {
            0
        } else {
            footer.len() + 1
        };
        if !rows.is_empty() {
            // Claude Code's search box sits right above its list.
            if !view.searchable || has_detail {
                out.push(Line::from(""));
            }
            let room = budget.saturating_sub(out.len() + fixed_after);
            let selected_row = item_rows.get(view.selected).copied().unwrap_or(0);
            out.extend(window(rows, selected_row, room, dim));
        }
        if !footer.is_empty() {
            out.push(Line::from(""));
            out.extend(footer);
        }
        out
    }
}
