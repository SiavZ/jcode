// Purpose: Wrap the streaming reply and reuse the part that can no longer change.
// Invariants: The reused head must match generation, width and alignment. Only the tail is wrapped again.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/streaming.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

pub(super) fn prepare_streaming_cached(
    app: &dyn TuiState,
    width: u16,
    prefix_blank: bool,
) -> PreparedMessages {
    let streaming = app.streaming_text();
    if streaming.is_empty() {
        return empty_prepared_messages();
    }

    // Read before rendering: see `stamp_mermaid_pending`.
    let mermaid_epoch_before = crate::tui::mermaid::deferred_render_epoch();
    let centered = app.centered_mode();
    markdown::set_center_code_blocks(centered);
    let display_width = width.saturating_sub(4) as usize;

    let content_width = if centered {
        display_width.clamp(1, 96)
    } else {
        display_width
    };
    let mut md_lines = app.render_streaming_markdown(content_width);
    if centered {
        markdown::recenter_structured_blocks_for_display(&mut md_lines, display_width);
    }
    let align = if centered {
        ratatui::layout::Alignment::Center
    } else {
        ratatui::layout::Alignment::Left
    };

    // The renderer names the leading lines it did not re-render. They are
    // only reusable here when a blank line follows them: display recentering
    // above works on runs of non-blank lines, so a run that crossed the
    // boundary could have shifted them.
    let (stable_generation, stable_len) = app.streaming_markdown_stable_prefix();
    let head_md_lines = if stable_len > 0
        && md_lines
            .get(stable_len)
            .is_some_and(|line| line.spans.iter().all(|span| span.content.is_empty()))
    {
        stable_len
    } else {
        0
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    if prefix_blank {
        lines.push(Line::from(""));
    }
    for line in md_lines {
        lines.push(align_if_unset(line, align));
    }

    // Streaming replies need the same copy targets as finalized messages.
    // Extract before wrapping, then map the ranges after joining the cached
    // stable head and live tail so targets spanning that boundary stay intact.
    let copy_targets = markdown::extract_copy_targets_from_rendered_lines(&lines);
    let mut prepared = if head_md_lines == 0 {
        wrap_lines(lines, &[], &[], &[], width)
    } else {
        let head_len = head_md_lines + usize::from(prefix_blank);
        let key = StreamingHeadKey {
            generation: stable_generation,
            head_len,
            width,
            centered,
            prefix_blank,
        };
        let tail_lines = lines.split_off(head_len);
        let head = STREAMING_HEAD_WRAP.with(|cache| {
            let mut cache = cache.borrow_mut();
            match cache.as_ref() {
                Some((cached_key, head)) if *cached_key == key => Arc::clone(head),
                _ => {
                    let head = Arc::new(wrap_lines(lines, &[], &[], &[], width));
                    *cache = Some((key, Arc::clone(&head)));
                    head
                }
            }
        });
        append_wrapped_tail(&head, wrap_lines(tail_lines, &[], &[], &[], width))
    };
    prepared.copy_targets = copy_targets
        .into_iter()
        .map(|target| {
            let wrapped_row = |raw_line| {
                prepared
                    .wrapped_line_map
                    .partition_point(|map| map.raw_line < raw_line)
            };
            CopyTarget {
                kind: target.kind,
                content: target.content,
                start_line: wrapped_row(target.start_raw_line),
                end_line: wrapped_row(target.end_raw_line),
                badge_line: wrapped_row(target.badge_raw_line),
            }
        })
        .collect();
    stamp_mermaid_pending(&mut prepared, mermaid_epoch_before);
    prepared
}

/// Identifies the wrapped form of the stable head of a streaming reply.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct StreamingHeadKey {
    generation: u64,
    head_len: usize,
    width: u16,
    centered: bool,
    prefix_blank: bool,
}

thread_local! {
    // One entry: only the reply being streamed on this thread is ever asked for.
    pub(super) static STREAMING_HEAD_WRAP: std::cell::RefCell<Option<(StreamingHeadKey, Arc<PreparedMessages>)>> =
        const { std::cell::RefCell::new(None) };
}

/// Join two separately wrapped runs of lines into what wrapping them together
/// would have produced. Only valid for plain lines (no user prompts, edit
/// ranges or copy targets), which is all `wrap_lines` emits for streaming.
pub(super) fn append_wrapped_tail(
    head: &PreparedMessages,
    tail: PreparedMessages,
) -> PreparedMessages {
    let head_rows = head.wrapped_lines.len();
    let head_raw = head.raw_plain_lines.len();

    let mut wrapped_lines = Vec::with_capacity(head_rows + tail.wrapped_lines.len());
    wrapped_lines.extend(head.wrapped_lines.iter().cloned());
    wrapped_lines.extend(tail.wrapped_lines);

    let mut wrapped_plain_lines = Vec::with_capacity(wrapped_lines.len());
    wrapped_plain_lines.extend(head.wrapped_plain_lines.iter().cloned());
    wrapped_plain_lines.extend(tail.wrapped_plain_lines.iter().cloned());

    let mut wrapped_copy_offsets = Vec::with_capacity(wrapped_lines.len());
    wrapped_copy_offsets.extend(head.wrapped_copy_offsets.iter().copied());
    wrapped_copy_offsets.extend(tail.wrapped_copy_offsets.iter().copied());

    let mut raw_plain_lines = Vec::with_capacity(head_raw + tail.raw_plain_lines.len());
    raw_plain_lines.extend(head.raw_plain_lines.iter().cloned());
    raw_plain_lines.extend(tail.raw_plain_lines.iter().cloned());

    let mut wrapped_line_map = Vec::with_capacity(wrapped_lines.len());
    wrapped_line_map.extend(head.wrapped_line_map.iter().copied());
    wrapped_line_map.extend(tail.wrapped_line_map.iter().map(|map| WrappedLineMap {
        raw_line: map.raw_line + head_raw,
        ..*map
    }));

    let mut image_regions = head.image_regions.clone();
    image_regions.extend(tail.image_regions.iter().map(|region| {
        let mut region = *region;
        region.abs_line_idx += head_rows;
        region.end_line += head_rows;
        region
    }));

    PreparedMessages {
        wrapped_lines,
        wrapped_plain_lines: Arc::new(wrapped_plain_lines),
        wrapped_copy_offsets: Arc::new(wrapped_copy_offsets),
        raw_plain_lines: Arc::new(raw_plain_lines),
        wrapped_line_map: Arc::new(wrapped_line_map),
        image_regions,
        ..tail
    }
}
