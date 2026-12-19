// Purpose: Frame code and diagrams, select visible highlighting and finish incomplete streaming fences.
// Invariants: Preserve diagram stream ordinals, active registration policy and lazy off-screen placeholders.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: pulldown-cmark [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// └── crates/jcode-tui-markdown/src/render_state/blocks.rs
use super::*;

use crate::highlight::highlight_code;

impl RenderState {
    pub(super) fn start_code(&mut self, kind: CodeBlockKind<'_>) {
        self.dbg_code_blocks += 1;
        // Flush current line before code block
        self.flush();
        enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
        self.in_code_block = true;
        self.code_block_start_line = self.lines.len();
        self.code_block_lang = match kind {
            CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
            _ => None,
        };
        // Don't add header here - we'll add it at the end when we know the block width
        self.code_block_content.clear();
    }
    pub(super) fn end_code(&mut self) {
        // Check if this is a mermaid diagram
        let is_mermaid = should_render_mermaid_block(self.code_block_lang.as_deref());

        if is_mermaid {
            self.dbg_mermaid_blocks += 1;
            // Render mermaid diagram.
            // In streaming mode this updates only the ephemeral preview entry.
            let terminal_width = self
                .max_width
                .filter(|&w| w <= usize::from(u16::MAX))
                .map(|w| w as u16);
            let result = if self.streaming_mode {
                mermaid::render_mermaid_deferred_with_stream_scope(
                    &self.code_block_content,
                    terminal_width,
                    self.dbg_mermaid_blocks as u64,
                )
            } else if self.deferred_mermaid_mode {
                mermaid::render_mermaid_deferred_with_registration(
                    &self.code_block_content,
                    terminal_width,
                    mermaid_should_register_active(),
                )
            } else if !mermaid_should_register_active() {
                Some(mermaid::render_mermaid_untracked(
                    &self.code_block_content,
                    terminal_width,
                ))
            } else {
                Some(mermaid::render_mermaid_sized(
                    &self.code_block_content,
                    terminal_width,
                ))
            };
            match result {
                Some(result) => {
                    if self.streaming_mode
                        && let mermaid::RenderResult::Image {
                            hash,
                            width,
                            height,
                            ..
                        } = &result
                    {
                        mermaid::set_streaming_preview_diagram(*hash, *width, *height, None);
                    }
                    let mermaid_lines = mermaid::result_to_lines(result, self.max_width);
                    self.lines.extend(mermaid_lines);
                }
                None => {
                    self.lines.push(mermaid_sidebar_placeholder(
                        MERMAID_PENDING_PLACEHOLDER_TEXT,
                    ));
                }
            }
        } else {
            let visible = self.visible_range.as_ref().is_none_or(|range| {
                let end = self.code_block_start_line + self.code_block_content.lines().count() + 2;
                ranges_overlap(self.code_block_start_line..end, range.clone())
            });
            let highlighted = if visible {
                highlight_code_cached(&self.code_block_content, self.code_block_lang.as_deref())
            } else {
                placeholder_code_block(&self.code_block_content, self.code_block_lang.as_deref())
            };
            let lang_label = self.code_block_lang.as_deref().unwrap_or("");
            // Add header
            self.lines.push(
                Line::from(Span::styled(
                    format!("┌─ {} ", lang_label),
                    Style::default().fg(md_dim_color()),
                ))
                .left_aligned(),
            );

            // Add code lines
            for hl_line in highlighted {
                let mut spans = vec![Span::styled("│ ", Style::default().fg(md_dim_color()))];
                spans.extend(hl_line.spans);
                self.lines.push(Line::from(spans).left_aligned());
            }

            // Add footer
            self.lines.push(
                Line::from(Span::styled("└─", Style::default().fg(md_dim_color()))).left_aligned(),
            );
        }
        exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
        self.in_code_block = false;
        self.code_block_lang = None;
        self.code_block_content.clear();
        if self.at_top_level() {
            push_block_separator(
                &mut self.lines,
                MarkdownBlockKind::CodeBlock,
                self.spacing_mode,
            );
        }
    }
    pub(crate) fn finish_streaming_code(&mut self) {
        // Handle incomplete code block (streaming case)
        // If we're still inside a code block, render what we have so far
        if self.in_code_block && !self.code_block_content.is_empty() {
            let is_mermaid = should_render_mermaid_block(self.code_block_lang.as_deref());

            if is_mermaid {
                // For mermaid, show "rendering..." placeholder while streaming
                let dim = Style::default().fg(md_dim_color());
                self.lines
                    .push(Line::from(Span::styled("┌─ mermaid (streaming...) ", dim)));
                // Show first few lines of the diagram source
                for source_line in self.code_block_content.lines().take(5) {
                    self.lines.push(Line::from(vec![
                        Span::styled("│ ", dim),
                        Span::styled(source_line.to_string(), Style::default().fg(code_fg())),
                    ]));
                }
                if self.code_block_content.lines().count() > 5 {
                    self.lines.push(Line::from(Span::styled("│ ...", dim)));
                }
                self.lines.push(Line::from(Span::styled("└─", dim)));
            } else {
                // Regular code block - render what we have
                let lang_str = self.code_block_lang.as_deref().unwrap_or("");
                let header = format!(
                    "┌─ {} (streaming...)",
                    if lang_str.is_empty() {
                        "code"
                    } else {
                        lang_str
                    }
                );
                self.lines.push(Line::from(Span::styled(
                    header,
                    Style::default().fg(md_dim_color()),
                )));

                // Render code with syntax highlighting
                let highlighted =
                    highlight_code(&self.code_block_content, self.code_block_lang.as_deref());
                for line in highlighted {
                    let mut prefixed =
                        vec![Span::styled("│ ", Style::default().fg(md_dim_color()))];
                    prefixed.extend(line.spans);
                    self.lines.push(Line::from(prefixed));
                }
                // Show cursor to indicate more content coming
                self.lines.push(Line::from(Span::styled(
                    "│ ▌",
                    Style::default().fg(md_dim_color()),
                )));
                self.lines.push(Line::from(Span::styled(
                    "└─",
                    Style::default().fg(md_dim_color()),
                )));
            }
        }
    }
}
