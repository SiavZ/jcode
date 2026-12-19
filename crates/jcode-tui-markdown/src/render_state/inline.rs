// Purpose: Render text, math, HTML, task markers and line breaks in the current Markdown context.
// Invariants: Keep reasoning style across split events and route table and image content into their own buffers.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-render-core/src/math.rs
// ├── crates/jcode-render-core/src/reasoning.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── external: pulldown-cmark [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// └── crates/jcode-tui-markdown/src/render_state/blocks.rs
use super::*;

impl RenderState {
    pub(super) fn inline(&mut self, event: Event<'_>) {
        match event {
            Event::Code(code) => {
                if self.in_image {
                    self.image_alt.push_str(&code);
                    return;
                }
                // Inline code - handle differently in tables vs regular text
                if self.in_table {
                    self.current_cell.push_str(&code);
                } else {
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    self.current_spans.push(Span::styled(
                        code.to_string(),
                        apply_inline_decorations(
                            Style::default().fg(code_fg()).bg(code_bg()),
                            self.strike,
                            !self.link_targets.is_empty(),
                        ),
                    ));
                }
            }

            Event::InlineMath(math) => {
                if self.in_image {
                    self.image_alt.push('$');
                    self.image_alt.push_str(&math);
                    self.image_alt.push('$');
                    return;
                }
                if self.in_table {
                    match self.latex_mode {
                        LatexRenderingMode::None => {
                            self.current_cell.push_str(&format!("${math}$"))
                        }
                        LatexRenderingMode::Unicode | LatexRenderingMode::Image => {
                            self.current_cell
                                .push_str(&jcode_render_core::render_inline_latex(&math));
                        }
                    }
                } else {
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    // Inline math must stay inline with the surrounding
                    // sentence: image rendering is block-level, so even in
                    // Image mode use the Unicode span. Standalone `$...$`
                    // lines are already promoted to display math during
                    // preprocessing and take the image path there.
                    match self.latex_mode {
                        LatexRenderingMode::None => {
                            self.current_spans.push(raw_math_inline_span(&math))
                        }
                        LatexRenderingMode::Unicode | LatexRenderingMode::Image => {
                            self.current_spans.push(math_inline_span(&math));
                        }
                    }
                }
            }

            Event::DisplayMath(math) => {
                if self.in_image {
                    self.image_alt.push_str("$$");
                    self.image_alt.push_str(&math);
                    self.image_alt.push_str("$$");
                    return;
                }
                self.flush();
                if self.in_table {
                    match self.latex_mode {
                        LatexRenderingMode::None => {
                            self.current_cell.push_str(&format!("$${math}$$"))
                        }
                        LatexRenderingMode::Unicode | LatexRenderingMode::Image => {
                            self.current_cell
                                .push_str(&jcode_render_core::render_inline_latex(&math));
                        }
                    }
                } else {
                    let block_start = self.lines.len();
                    let mut toolchain_fallback = false;
                    let rendered = match self.latex_mode {
                        LatexRenderingMode::None => raw_math_display_lines(&math),
                        LatexRenderingMode::Unicode => math_display_lines(&math),
                        LatexRenderingMode::Image
                            if self.blockquote_depth == 0
                                && !self.in_definition_list
                                && !self.in_footnote_definition =>
                        {
                            // pulldown-cmark preserves the indentation used to
                            // nest display math inside a list item. That
                            // whitespace is Markdown structure, not TeX source,
                            // and can make native/image renderers reject an
                            // otherwise valid expression.
                            latex_image_lines(math.trim(), true, self.max_width).unwrap_or_else(
                                || {
                                    toolchain_fallback = true;
                                    math_display_lines(&math)
                                },
                            )
                        }
                        LatexRenderingMode::Image => math_display_lines(&math),
                    };
                    for line in rendered {
                        self.lines
                            .push(with_blockquote_prefix(line, self.blockquote_depth));
                    }
                    if toolchain_fallback {
                        push_latex_install_hint_if_needed(
                            &mut self.lines,
                            &mut self.latex_hint_shown,
                        );
                    }
                    record_centered_independent_block(
                        &mut self.centered_blocks,
                        block_start,
                        self.lines.len(),
                    );
                    if self.at_top_level() {
                        push_block_separator(
                            &mut self.lines,
                            MarkdownBlockKind::DisplayMath,
                            self.spacing_mode,
                        );
                    }
                }
            }

            Event::Text(text) => {
                if self.in_code_block {
                    self.code_block_content.push_str(&text);
                } else if self.in_image {
                    self.image_alt.push_str(&text);
                } else if self.in_table {
                    self.current_cell.push_str(&text);
                } else {
                    // "Thought for X.Xs" footers and streamed reasoning lines
                    // (italic, sentinel-wrapped) render dim with no gutter.
                    let is_thinking_duration =
                        text.starts_with("Thought for ") && text.ends_with('s');
                    // The sentinel can appear at the start and/or end of the line
                    // (and smart-punctuation may split it across events), so latch
                    // on its presence anywhere and strip every occurrence.
                    let has_sentinel = text.contains(crate::REASONING_SENTINEL);
                    if has_sentinel {
                        // Latch for the rest of this emphasis span so smart-
                        // punctuation splits keep the dim/italic styling.
                        self.reasoning_emphasis = true;
                    }
                    let is_reasoning = self.reasoning_emphasis;
                    let stripped;
                    let text: &str = if has_sentinel {
                        stripped = text.replace(crate::REASONING_SENTINEL, "");
                        &stripped
                    } else {
                        &text
                    };
                    let mut style = if is_thinking_duration || is_reasoning {
                        Style::default().fg(md_dim_color()).italic()
                    } else {
                        match (self.bold, self.italic) {
                            (true, true) => Style::default().fg(bold_color()).bold().italic(),
                            (true, false) => Style::default().fg(bold_color()).bold(),
                            (false, true) => Style::default().fg(text_color()).italic(),
                            (false, false) => Style::default().fg(text_color()),
                        }
                    };
                    if let Some(color) = self.prose_color {
                        style = style.fg(color);
                    }
                    style =
                        apply_inline_decorations(style, self.strike, !self.link_targets.is_empty());
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    self.current_spans
                        .push(Span::styled(text.to_string(), style));
                }
            }

            Event::SoftBreak => {
                if self.in_image {
                    self.image_alt.push(' ');
                } else if !self.in_code_block {
                    if self.blockquote_depth > 0 {
                        self.flush();
                    } else {
                        self.current_spans.push(Span::raw(" "));
                    }
                }
            }
            Event::HardBreak => {
                if self.in_image {
                    self.image_alt.push(' ');
                } else if !self.in_code_block {
                    self.flush();
                }
            }

            Event::Rule => {
                self.flush();
                let block_start = self.lines.len();
                let width = rendered_rule_width(self.max_width);
                let rule = Span::styled("─".repeat(width), Style::default().fg(md_dim_color()));
                self.lines.push(with_blockquote_prefix(
                    Line::from(rule).left_aligned(),
                    self.blockquote_depth,
                ));
                record_centered_independent_block(
                    &mut self.centered_blocks,
                    block_start,
                    self.lines.len(),
                );
                if self.at_top_level() {
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::Rule,
                        self.spacing_mode,
                    );
                }
            }

            Event::Html(html) => {
                self.flush();
                let block_start = self.lines.len();
                for raw in html.lines() {
                    let span =
                        Span::styled(raw.to_string(), Style::default().fg(html_fg()).italic());
                    self.lines.push(with_blockquote_prefix(
                        Line::from(span).left_aligned(),
                        self.blockquote_depth,
                    ));
                }
                record_centered_independent_block(
                    &mut self.centered_blocks,
                    block_start,
                    self.lines.len(),
                );
                if self.at_top_level() {
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::HtmlBlock,
                        self.spacing_mode,
                    );
                }
            }

            Event::InlineHtml(html) => {
                if self.in_image {
                    self.image_alt.push_str(&html);
                } else if self.in_table {
                    self.current_cell.push_str(&html);
                } else {
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    self.current_spans.push(Span::styled(
                        html.to_string(),
                        Style::default().fg(html_fg()).italic(),
                    ));
                }
            }

            Event::FootnoteReference(label) => {
                if self.in_image {
                    self.image_alt.push_str(&format!("[^{}]", label));
                } else if self.in_table {
                    self.current_cell.push_str(&format!("[^{}]", label));
                } else {
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    self.current_spans.push(Span::styled(
                        format!("[^{}]", label),
                        Style::default().fg(md_dim_color()),
                    ));
                }
            }

            Event::TaskListMarker(checked) => {
                if self.in_table {
                    self.current_cell
                        .push_str(if checked { "[x] " } else { "[ ] " });
                } else {
                    ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                    self.current_spans.push(Span::styled(
                        if checked { "[x] " } else { "[ ] " },
                        Style::default().fg(md_dim_color()),
                    ));
                }
            }

            _ => {}
        }
    }
}

fn rendered_rule_width(max_width: Option<usize>) -> usize {
    match max_width {
        Some(width) if center_code_blocks() => width.min(RULE_LEN),
        Some(width) => width,
        None => RULE_LEN,
    }
}
