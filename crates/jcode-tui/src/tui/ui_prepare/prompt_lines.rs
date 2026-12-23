// Purpose: Build the numbered rows of a user prompt with its accent colors.
// Invariants: The prompt number is absolute, including prompts hidden by compaction.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/prompt_lines.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
use super::*;

fn user_prompt_number_style(color: Color) -> Style {
    Style::default().fg(color).bg(user_bg())
}

fn user_prompt_accent_style() -> Style {
    Style::default().fg(user_color()).bg(user_bg())
}

fn user_prompt_text_style() -> Style {
    Style::default().fg(user_text()).bg(user_bg())
}

#[expect(
    clippy::too_many_arguments,
    reason = "User prompt rendering updates the prepared-line side tables together"
)]
pub(super) fn push_user_prompt_lines(
    lines: &mut Vec<Line<'static>>,
    raw_plain_lines: &mut Vec<String>,
    line_raw_overrides: &mut Vec<Option<WrappedLineMap>>,
    line_copy_offsets: &mut Vec<usize>,
    user_line_indices: &mut Vec<usize>,
    prompt_num: usize,
    num_color: Color,
    content: &str,
    align: ratatui::layout::Alignment,
) {
    let prefix_width = unicode_width::UnicodeWidthStr::width(prompt_num.to_string().as_str())
        + unicode_width::UnicodeWidthStr::width("› ");
    // Callers supply already projected user-facing content.
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    for (line_idx, content_line) in normalized.split('\n').enumerate() {
        let raw_line = raw_plain_lines.len();
        raw_plain_lines.push(content_line.to_string());
        let prompt_width = unicode_width::UnicodeWidthStr::width(content_line);
        let rendered_line_idx = lines.len();
        let is_first_line = line_idx == 0;
        if is_first_line {
            user_line_indices.push(rendered_line_idx);
        }

        let prefix_spans = if is_first_line {
            vec![
                Span::styled(
                    format!("{}", prompt_num),
                    user_prompt_number_style(num_color),
                ),
                Span::styled("› ", user_prompt_accent_style()),
            ]
        } else {
            vec![Span::styled(
                " ".repeat(prefix_width),
                user_prompt_accent_style(),
            )]
        };
        let mut spans = prefix_spans;
        spans.push(Span::styled(
            content_line.to_string(),
            user_prompt_text_style(),
        ));
        lines.push(Line::from(spans).alignment(align));
        line_raw_overrides.push(Some(WrappedLineMap {
            raw_line,
            start_col: 0,
            end_col: prompt_width,
        }));
        line_copy_offsets.push(prefix_width);
    }
}
