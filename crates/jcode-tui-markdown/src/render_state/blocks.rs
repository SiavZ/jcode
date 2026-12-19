// Purpose: Apply Markdown tag transitions for headings, quotes, lists, links, images and tables.
// Invariants: Maintain nested block boundaries and register local inline images only during full renders.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-render-core/src/model.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: pulldown-cmark [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// └── crates/jcode-tui-markdown/src/render_state.rs
use super::*;

impl RenderState {
    pub(crate) fn handle_event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                self.dbg_headings += 1;
                self.flush();
                self.heading_level = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                if !self.current_spans.is_empty() {
                    // Choose color based on heading level
                    let color = match self.heading_level {
                        Some(1) => heading_h1_color(),
                        Some(2) => heading_h2_color(),
                        Some(3) => heading_h3_color(),
                        _ => heading_color(),
                    };

                    let underline = matches!(self.heading_level, Some(1) | Some(2));
                    let heading_spans: Vec<Span<'static>> = self
                        .current_spans
                        .drain(..)
                        .map(|s| {
                            let mut style = if self.prose_color.is_some() {
                                // Text events already carry the prose override. Keep
                                // semantic code/link/image styles inside headings.
                                s.style.bold()
                            } else {
                                Style::default().fg(color).bold()
                            };
                            if underline {
                                style = style.underlined();
                            }
                            Span::styled(s.content.to_string(), style)
                        })
                        .collect();
                    self.lines.push(Line::from(heading_spans));
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::Heading,
                        self.spacing_mode,
                    );
                }
                self.heading_level = None;
            }

            Event::Start(Tag::Strong) => self.bold = true,
            Event::End(TagEnd::Strong) => self.bold = false,

            Event::Start(Tag::Emphasis) => self.italic = true,
            Event::End(TagEnd::Emphasis) => {
                self.italic = false;
                self.reasoning_emphasis = false;
            }

            Event::Start(Tag::Strikethrough) => self.strike = true,
            Event::End(TagEnd::Strikethrough) => self.strike = false,

            Event::Start(Tag::BlockQuote(_)) => {
                self.dbg_blockquotes += 1;
                self.flush();
                enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.blockquote_starts.push(self.lines.len());
                self.blockquote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.flush();
                if let Some(start) = self.blockquote_starts.pop() {
                    fill_blockquote_separators(&mut self.lines[start..], self.blockquote_depth);
                }
                self.blockquote_depth = self.blockquote_depth.saturating_sub(1);
                exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                if self.at_top_level() {
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::BlockQuote,
                        self.spacing_mode,
                    );
                }
            }

            Event::Start(Tag::List(start)) => {
                enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                let start_index = start.unwrap_or(1);
                let state = ListRenderState {
                    ordered: start.is_some(),
                    next_index: start_index,
                    item_line_starts: Vec::new(),
                    max_marker_digits: start_index.to_string().len(),
                };
                self.list_stack.push(state);
            }
            Event::End(TagEnd::List(_)) => {
                self.flush();
                if let Some(state) = self.list_stack.pop()
                    && center_code_blocks()
                    && state.ordered
                {
                    align_ordered_list_markers(
                        &mut self.lines,
                        &state.item_line_starts,
                        state.max_marker_digits,
                    );
                }
                exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                if self.at_top_level() {
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::List,
                        self.spacing_mode,
                    );
                }
            }

            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            }) => {
                self.link_targets.push((
                    dest_url.to_string(),
                    link_type == pulldown_cmark::LinkType::Autolink,
                ));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, autolink)) = self.link_targets.pop()
                    && self.show_link_urls
                    && !url.is_empty()
                    && !autolink
                {
                    self.current_spans.push(Span::styled(
                        format!(" ({})", url),
                        Style::default().fg(md_dim_color()),
                    ));
                }
            }

            Event::Start(Tag::Image { dest_url, .. }) => {
                self.in_image = true;
                self.image_url = Some(dest_url.to_string());
                self.image_alt.clear();
            }
            Event::End(TagEnd::Image) => {
                let alt_trimmed = self.image_alt.trim().to_string();
                let alt = if alt_trimmed.is_empty() {
                    "image".to_string()
                } else {
                    alt_trimmed.clone()
                };
                let url = self.image_url.take();
                let mut rendered_inline = false;
                if self.visible_range.is_none()
                    && !self.in_table
                    && let Some(ref raw_url) = url
                    && let Some(local_path) =
                        crate::markdown_links::resolve_local_markdown_image_path(raw_url)
                    && mermaid::image_protocol_available()
                    && let Some((hash, width, height)) =
                        mermaid::register_markdown_image_with_dims(&local_path)
                {
                    let chat_width =
                        self.max_width.unwrap_or(80).clamp(20, u16::MAX as usize) as u16;
                    let (rows, cols) = mermaid::inline_fit_geometry(width, height, chat_width, 28);
                    self.flush();
                    self.lines
                        .extend(mermaid::inline_image_placeholder_lines(hash, rows, cols));
                    if !alt_trimmed.is_empty() {
                        self.lines.push(Line::from(Span::styled(
                            format!("  {}", alt_trimmed),
                            Style::default().fg(md_dim_color()),
                        )));
                    }
                    rendered_inline = true;
                }
                if !rendered_inline {
                    let label = if let Some(url) = url {
                        format!("[image: {}] ({})", alt, url)
                    } else {
                        format!("[image: {}]", alt)
                    };
                    if self.in_table {
                        self.current_cell.push_str(&label);
                    } else {
                        ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                        self.current_spans
                            .push(Span::styled(label, Style::default().fg(md_dim_color())));
                    }
                }
                self.in_image = false;
                self.image_alt.clear();
            }

            Event::Start(Tag::FootnoteDefinition(label)) => {
                self.flush();
                enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.in_footnote_definition = true;
                ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                self.current_spans.push(Span::styled(
                    format!("[^{}]: ", label),
                    Style::default().fg(md_dim_color()),
                ));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                self.flush();
                exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.in_footnote_definition = false;
            }

            Event::Start(Tag::DefinitionList) => {
                self.flush();
                enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.in_definition_list = true;
            }
            Event::End(TagEnd::DefinitionList) => {
                self.flush();
                exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.in_definition_list = false;
                if self.blockquote_depth == 0
                    && self.list_stack.is_empty()
                    && !self.in_footnote_definition
                {
                    push_block_separator(
                        &mut self.lines,
                        MarkdownBlockKind::DefinitionList,
                        self.spacing_mode,
                    );
                }
            }
            Event::Start(Tag::DefinitionListTitle) => {
                self.flush();
                ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                self.current_spans
                    .push(Span::styled("• ", Style::default().fg(md_dim_color())));
            }
            Event::End(TagEnd::DefinitionListTitle) => {
                self.flush();
            }
            Event::Start(Tag::DefinitionListDefinition) => {
                self.flush();
                ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                self.current_spans
                    .push(Span::styled("  -> ", Style::default().fg(md_dim_color())));
                self.in_definition_item = true;
            }
            Event::End(TagEnd::DefinitionListDefinition) => {
                self.flush();
                self.in_definition_item = false;
            }

            Event::Start(Tag::CodeBlock(kind)) => self.start_code(kind),
            Event::End(TagEnd::CodeBlock) => self.end_code(),
            Event::Start(Tag::Paragraph) => {
                ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                if self.in_definition_item && self.current_spans.is_empty() {
                    self.current_spans
                        .push(Span::styled("  ", Style::default().fg(md_dim_color())));
                }
            }
            Event::End(TagEnd::Paragraph) => {
                self.flush();
                push_block_separator(
                    &mut self.lines,
                    MarkdownBlockKind::Paragraph,
                    self.spacing_mode,
                );
            }

            Event::Start(Tag::Item) => {
                self.dbg_list_items += 1;
                self.flush();
                ensure_blockquote_prefix(&mut self.current_spans, self.blockquote_depth);
                let item_line_start = self.lines.len();
                let depth = self.list_stack.len().saturating_sub(1);
                let indent = "  ".repeat(depth);
                let marker = if let Some(state) = self.list_stack.last_mut() {
                    if state.ordered {
                        let idx = state.next_index;
                        state.next_index = state.next_index.saturating_add(1);
                        state.max_marker_digits =
                            state.max_marker_digits.max(idx.to_string().len());
                        state.item_line_starts.push(item_line_start);
                        format!("{}{}. ", indent, idx)
                    } else {
                        format!("{}• ", indent)
                    }
                } else {
                    "• ".to_string()
                };
                self.current_spans
                    .push(Span::styled(marker, Style::default().fg(md_dim_color())));
            }
            Event::End(TagEnd::Item) => {
                self.flush();
            }

            // Table handling
            Event::Start(Tag::Table(ref aligns)) => {
                self.table_alignments = aligns
                    .iter()
                    .map(|align| match align {
                        pulldown_cmark::Alignment::Right => jcode_render_core::Alignment::Right,
                        pulldown_cmark::Alignment::Center => jcode_render_core::Alignment::Center,
                        _ => jcode_render_core::Alignment::Left,
                    })
                    .collect();
                self.dbg_tables += 1;
                // Flush any pending content
                self.flush();
                enter_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                self.in_table = true;
                self.table_rows.clear();
            }
            Event::End(TagEnd::Table) => {
                // Render the collected table
                if !self.table_rows.is_empty() {
                    let rendered = render_table_aligned(
                        &self.table_rows,
                        self.max_width,
                        &self.table_alignments,
                    );
                    self.lines.extend(rendered);
                    exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                    if self.at_top_level() {
                        push_block_separator(
                            &mut self.lines,
                            MarkdownBlockKind::Table,
                            self.spacing_mode,
                        );
                    }
                } else {
                    exit_centered_structured_block(&mut self.centered_blocks, self.lines.len());
                }
                self.in_table = false;
                self.table_rows.clear();
            }
            Event::Start(Tag::TableHead) => {
                self.table_row.clear();
            }
            Event::End(TagEnd::TableHead) => {
                if !self.table_row.is_empty() {
                    self.table_rows.push(self.table_row.clone());
                }
                self.table_row.clear();
            }
            Event::Start(Tag::TableRow) => {
                self.table_row.clear();
            }
            Event::End(TagEnd::TableRow) => {
                if !self.table_row.is_empty() {
                    self.table_rows.push(self.table_row.clone());
                }
                self.table_row.clear();
            }
            Event::Start(Tag::TableCell) => {
                self.current_cell.clear();
            }
            Event::End(TagEnd::TableCell) => {
                self.table_row.push(self.current_cell.trim().to_string());
                self.current_cell.clear();
            }

            Event::Start(Tag::MetadataBlock(_)) => {
                self.flush();
            }
            Event::End(TagEnd::MetadataBlock(_)) => {
                self.flush();
            }
            event => self.inline(event),
        }
    }
}
