// Purpose: Render the diff frame below an edit tool row.
// Invariants: Collapse a large diff to its first and last lines unless the full diff is requested.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tool_inline_diff.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// └── crates/jcode-tui/src/tui/ui_tools/patch_summary.rs
use super::*;

pub(super) fn push_inline_diff(
    lines: &mut Vec<Line<'static>>,
    tc: &ToolCall,
    change_lines: &[ParsedDiffLine],
    full_inline: bool,
    row_width: usize,
    width: u16,
) {
    let file_path_for_ext = tc
        .input
        .get("file_path")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            tc.input
                .get("patch_text")
                .and_then(|v| v.as_str())
                .and_then(
                    |patch_text| match tools_ui::edit_render_name(&tc.name, &tc.input) {
                        "apply_patch" => tools_ui::extract_apply_patch_primary_file(patch_text),
                        "patch" => tools_ui::extract_unified_patch_primary_file(patch_text),
                        _ => None,
                    },
                )
        });
    const MAX_DIFF_LINES: usize = MAX_INLINE_DIFF_LINES;
    let total_changes = change_lines.len();
    let additions = change_lines
        .iter()
        .filter(|line| line.kind == DiffLineKind::Add)
        .count();
    let deletions = change_lines
        .iter()
        .filter(|line| line.kind == DiffLineKind::Del)
        .count();

    let (display_lines, truncated, half_point): (Vec<&ParsedDiffLine>, bool, usize) =
        if full_inline || total_changes <= MAX_DIFF_LINES {
            (change_lines.iter().collect(), false, usize::MAX)
        } else {
            let half = MAX_DIFF_LINES / 2;
            let mut result: Vec<&ParsedDiffLine> = change_lines.iter().take(half).collect();
            result.extend(change_lines.iter().skip(total_changes - half));
            (result, true, half)
        };

    let pad_str = "";

    let diff_file_path =
        |line: &ParsedDiffLine| line.file_path.clone().or_else(|| file_path_for_ext.clone());
    let first_file_path = display_lines.first().and_then(|line| diff_file_path(line));
    lines.push(inline_diff_header(
        "╭─",
        Some((additions, deletions)),
        first_file_path.as_deref(),
        row_width,
    ));

    let mut shown_truncation = false;
    let mut previous_file_path = first_file_path;
    let number_width = change_lines
        .iter()
        .map(|line| line.prefix.trim().trim_end_matches(['+', '-']).len())
        .max()
        .unwrap_or(0);

    for (i, line) in display_lines.iter().enumerate() {
        if truncated && !shown_truncation && i >= half_point {
            let skipped = total_changes - MAX_DIFF_LINES;
            lines.push(
                super::super::truncate_line_with_ellipsis_to_width(
                    &Line::from(Span::styled(
                        format!("{}│ ... {} more changes ...", pad_str, skipped),
                        Style::default().fg(dim_color()),
                    )),
                    row_width,
                )
                .alignment(ratatui::layout::Alignment::Left),
            );
            shown_truncation = true;
        }

        let current_file_path = diff_file_path(line);
        if i > 0 && current_file_path != previous_file_path {
            lines.push(inline_diff_header(
                "├─",
                None,
                current_file_path.as_deref(),
                row_width,
            ));
        }
        previous_file_path = current_file_path.clone();

        if full_inline {
            let file_ext = current_file_path
                .as_deref()
                .and_then(|p| std::path::Path::new(p).extension())
                .and_then(|e| e.to_str());
            lines.extend(expanded_diff_row(line, file_ext, number_width, row_width));
            continue;
        }

        let base_color = if line.kind == DiffLineKind::Add {
            diff_add_color()
        } else {
            diff_del_color()
        };

        let border_prefix = format!("{}│ ", pad_str);
        let prefix_visual_width = unicode_width::UnicodeWidthStr::width(border_prefix.as_str())
            + unicode_width::UnicodeWidthStr::width(line.prefix.as_str());
        let max_content_width = row_width.saturating_sub(prefix_visual_width);

        let mut spans: Vec<Span<'static>> = vec![
            Span::styled(border_prefix, Style::default().fg(dim_color())),
            Span::styled(line.prefix.clone(), Style::default().fg(base_color)),
        ];

        if !line.content.is_empty() {
            let content = &line.content;
            let file_ext = current_file_path
                .as_deref()
                .and_then(|p| std::path::Path::new(p).extension())
                .and_then(|e| e.to_str());
            let content_vis_width = unicode_width::UnicodeWidthStr::width(content.as_str());
            if !full_inline && max_content_width > 1 && content_vis_width > max_content_width {
                let mut end = 0;
                let mut vis_w = 0;
                let limit = max_content_width.saturating_sub(1);
                for (i, ch) in content.char_indices() {
                    let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                    if vis_w + cw > limit {
                        break;
                    }
                    vis_w += cw;
                    end = i + ch.len_utf8();
                }
                let truncated = &content[..end];
                let highlighted = markdown::highlight_line(truncated, file_ext);
                for span in highlighted {
                    spans.push(tint_span_with_diff_color(span, base_color));
                }
                spans.push(Span::styled("…", Style::default().fg(dim_color())));
            } else {
                let highlighted = markdown::highlight_line(content.as_str(), file_ext);
                for span in highlighted {
                    spans.push(tint_span_with_diff_color(span, base_color));
                }
            }
        }

        lines.push(Line::from(spans).alignment(ratatui::layout::Alignment::Left));
    }

    let footer = format!("{pad_str}╰─");
    lines.push(
        super::super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(footer, Style::default().fg(dim_color()))),
            width as usize,
        )
        .alignment(ratatui::layout::Alignment::Left),
    );
}
