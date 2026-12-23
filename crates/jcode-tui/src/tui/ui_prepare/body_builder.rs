// Purpose: Render the display messages into one wrapped body with copy, image and edit positions.
// Invariants: Positions always refer to wrapped lines of the same body, in message order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchor_buckets.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_message_rendering.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
use super::*;

/// Immutable per-build render context shared by the full and incremental body
/// builders. Holding this in one place keeps the single per-message renderer
/// (`render_message_into`) free of divergence between the two entry points.
pub(super) struct BodyRenderCtx<'a> {
    pub(super) app: Option<&'a dyn TuiState>,
    pub(super) diff_mode: crate::config::DiffDisplayMode,
    pub(super) width: u16,
    pub(super) centered: bool,
    /// Number rendered next to the first user prompt = global prompt count +
    /// number of prompts hidden by compaction.
    pub(super) prompt_number_offset: usize,
    pub(super) total_prompts: usize,
    pub(super) pending_count: usize,
    pub(super) anchored_images: Arc<super::inline_image_ui::AnchoredInlineImages>,
    pub(super) inline_images_visible: bool,
    pub(super) messages: &'a [DisplayMessage],
    pub(super) swarm_members: Vec<crate::protocol::SwarmMemberStatus>,
}

impl<'a> BodyRenderCtx<'a> {
    pub(super) fn live(app: &'a dyn TuiState, width: u16) -> Self {
        Self {
            app: Some(app),
            diff_mode: app.diff_mode(),
            width,
            centered: app.centered_mode(),
            prompt_number_offset: app.compacted_hidden_user_prompts(),
            total_prompts: app.display_user_message_count(),
            pending_count: input_ui::pending_prompt_count(app),
            anchored_images: super::inline_image_ui::resolve_anchored_items_cached(app),
            inline_images_visible: app.inline_images_visible(),
            messages: app.display_messages(),
            swarm_members: app.swarm_members_for_transcript(),
        }
    }
}

/// Mutable accumulator for one body build. Both `prepare_body` (full) and
/// `prepare_body_incremental` (tail only) push into one of these via the shared
/// `render_message_into`, guaranteeing byte-identical per-message output and
/// recording a per-message boundary table for prefix reuse.
#[derive(Default)]
pub(super) struct BodyAcc {
    pub(super) lines: Vec<Line<'static>>,
    pub(super) raw_plain_lines: Vec<String>,
    pub(super) line_raw_overrides: Vec<Option<WrappedLineMap>>,
    pub(super) line_copy_offsets: Vec<usize>,
    pub(super) user_line_indices: Vec<usize>,
    pub(super) user_prompt_texts: Vec<String>,
    pub(super) edit_tool_line_ranges: Vec<(usize, String, usize, usize, bool)>,
    pub(super) copy_targets: Vec<RawCopyTarget>,
    /// One entry per rendered message, in order: `(msg_hash, lines_len_after,
    /// raw_len_after, user_prompt_len_after)`. `lines_len_after` counts any
    /// separator blank pushed at the start of that message, so truncating the
    /// wrapped body at a boundary cleanly drops the message together with its
    /// leading blank. `raw_len_after` is the contiguous raw count, used to
    /// truncate the raw array in lockstep.
    pub(super) segments: Vec<(u64, usize, usize, usize)>,
    /// Next 1-based prompt number to assign. Seeded from the reused base in the
    /// incremental path so numbering continues without rescanning the prefix.
    pub(super) prompt_num: usize,
    /// 0-based ordinal of the next rendered user prompt excluding synthetic
    /// attached-image label messages; mirrors the session renderer's count.
    pub(super) anchor_prompt_ordinal: usize,
    /// True when a prior (reused) body already has content, so the first message
    /// rendered here still gets its leading separator blank.
    pub(super) body_has_content: bool,
}

impl BodyAcc {
    pub(super) fn wrap(self, width: u16) -> PreparedMessages {
        wrap_lines_with_map(
            self.lines,
            &self.raw_plain_lines,
            &self.line_raw_overrides,
            &self.line_copy_offsets,
            &self.user_line_indices,
            &self.user_prompt_texts,
            width,
            &self.edit_tool_line_ranges,
            &self.copy_targets,
            &self.segments,
        )
    }

    /// Push a fully-rendered display line whose raw selection text is the line
    /// itself (no logical-line mapping). Seeds a contiguous raw entry and an
    /// explicit full-width override so the body's `raw_plain_lines` stays
    /// message-ordered. Keeping raws contiguous is what lets a tail-edit rebuild
    /// truncate both the wrapped arrays *and* the raw array at a message
    /// boundary, avoiding an unbounded raw leak across repeated tail edits (e.g.
    /// a streaming tool result that updates many times).
    pub(super) fn push_auto(&mut self, line: Line<'static>) {
        let raw_text = ui::line_plain_text(&line);
        let raw_width = unicode_width::UnicodeWidthStr::width(raw_text.as_str());
        let raw_line = self.raw_plain_lines.len();
        self.raw_plain_lines.push(raw_text);
        self.lines.push(line);
        self.line_raw_overrides.push(Some(WrappedLineMap {
            raw_line,
            start_col: 0,
            end_col: raw_width,
        }));
        self.line_copy_offsets.push(0);
    }

    /// Push a blank separator line. Routed through `push_auto` so it seeds a
    /// (empty) raw and keeps the raw array contiguous.
    pub(super) fn push_blank(&mut self) {
        self.push_auto(Line::from(""));
    }
}

pub(in crate::tui::ui) fn prepare_body(
    app: &dyn TuiState,
    width: u16,
    include_streaming: bool,
) -> PreparedMessages {
    // Read before rendering: a background diagram render completing mid-build
    // must leave the stamp already-stale (see `stamp_mermaid_pending`).
    let mermaid_epoch_before = crate::tui::mermaid::deferred_render_epoch();
    let centered = app.centered_mode();
    markdown::set_center_code_blocks(centered);
    let display_width = width.saturating_sub(4) as usize;

    let messages = app.display_messages();
    let images_start = Instant::now();
    // Images anchored to transcript messages render inline right after the
    // message that produced them (tool result or user prompt).
    let anchored_images = super::inline_image_ui::resolve_anchored_items_cached(app);
    let images_ms = images_start.elapsed().as_millis();
    let ctx = BodyRenderCtx {
        app: Some(app),
        diff_mode: app.diff_mode(),
        width,
        centered,
        prompt_number_offset: app.compacted_hidden_user_prompts(),
        total_prompts: app.display_user_message_count(),
        pending_count: input_ui::pending_prompt_count(app),
        anchored_images,
        inline_images_visible: app.inline_images_visible(),
        messages,
        swarm_members: app.swarm_members_for_transcript(),
    };
    let ctx_ms = images_start.elapsed().as_millis() - images_ms;

    let render_start = Instant::now();
    let mut acc = BodyAcc::default();
    let mut role_ms: std::collections::BTreeMap<&str, (u128, usize)> = Default::default();
    let mut slowest: (u128, usize, &str) = (0, 0, "");
    let mut tool_ms: std::collections::BTreeMap<String, (u128, usize)> = Default::default();
    for (msg_idx, msg) in messages.iter().enumerate() {
        let msg_start = Instant::now();
        render_message_into(&ctx, &mut acc, msg, msg_idx);
        let us = msg_start.elapsed().as_micros();
        if let Some(tool) = msg.tool_data.as_ref() {
            let entry = tool_ms
                .entry(tools_ui::canonical_tool_name(&tool.name).to_string())
                .or_default();
            entry.0 += us;
            entry.1 += 1;
        }
        let entry = role_ms.entry(msg.effective_role()).or_default();
        entry.0 += us;
        entry.1 += 1;
        if us > slowest.0 {
            slowest = (us, msg_idx, msg.effective_role());
        }
    }

    // Streaming output is appended after the message boundaries are recorded so
    // it is never treated as a reusable message segment (its content changes on
    // every token). `include_streaming` is false on the cached body path; this
    // branch only fires for the rare direct streaming preview.
    if include_streaming && app.is_processing() && !app.streaming_text().is_empty() {
        if !acc.lines.is_empty() {
            acc.lines.push(Line::from(""));
            acc.line_raw_overrides.push(None);
            acc.line_copy_offsets.push(0);
        }
        let content_width = if centered {
            display_width.clamp(1, 96)
        } else {
            display_width
        };
        let mut md_lines = app.render_streaming_markdown(content_width);
        if centered {
            markdown::recenter_structured_blocks_for_display(&mut md_lines, display_width);
        }
        let line_offset = acc.lines.len();
        acc.copy_targets.extend(
            assistant_message_copy_targets(app.streaming_text(), &md_lines)
                .into_iter()
                .map(|target| offset_copy_target(target, line_offset)),
        );
        let align = default_message_alignment("assistant", centered);
        for line in md_lines {
            acc.lines.push(align_if_unset(line, align));
            acc.line_raw_overrides.push(None);
            acc.line_copy_offsets.push(0);
        }
    }

    let render_ms = render_start.elapsed().as_millis();
    let wrap_start = Instant::now();
    let mut prepared = acc.wrap(width);
    let wrap_ms = wrap_start.elapsed().as_millis();
    if images_ms + ctx_ms + render_ms + wrap_ms >= 100 {
        crate::logging::info(&format!(
            "[TIMING] prepare_body: messages={}, images={images_ms}ms, ctx={ctx_ms}ms, render={render_ms}ms, wrap={wrap_ms}ms, wrapped_lines={}, by_role=[{}], by_tool=[{}], slowest={}us@{}({})",
            messages.len(),
            prepared.wrapped_lines.len(),
            role_ms
                .iter()
                .map(|(role, (us, n))| format!("{role}:{}ms/{n}", us / 1000))
                .collect::<Vec<_>>()
                .join(" "),
            {
                let mut tools: Vec<_> = tool_ms.iter().collect();
                tools.sort_by(|a, b| b.1.0.cmp(&a.1.0));
                tools
                    .iter()
                    .take(6)
                    .map(|(tool, (us, n))| format!("{tool}:{}ms/{n}", us / 1000))
                    .collect::<Vec<_>>()
                    .join(" ")
            },
            slowest.0,
            slowest.1,
            slowest.2
        ));
    }
    stamp_mermaid_pending(&mut prepared, mermaid_epoch_before);
    prepared
}
