// Purpose: Estimate the bytes behind the vectors, strings and maps of prepared content.
// Invariants: Count capacity, not length, for owned buffers. No cache is read here.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use ratatui::text::{Line, Span};
use std::sync::Arc;

use super::super::{CopyTarget, CopyTargetKind, EditToolRange, ImageRegion, WrappedLineMap};

pub(super) fn estimate_lines_bytes(lines: &[Line<'static>]) -> usize {
    lines
        .iter()
        .map(|line| {
            std::mem::size_of::<Line<'static>>()
                + line.spans.capacity() * std::mem::size_of::<Span<'static>>()
                + line
                    .spans
                    .iter()
                    .map(|span| span.content.len())
                    .sum::<usize>()
        })
        .sum()
}

pub(super) fn estimate_arc_string_vec_bytes(values: &Arc<Vec<String>>) -> usize {
    std::mem::size_of::<Vec<String>>()
        + values.capacity() * std::mem::size_of::<String>()
        + values.iter().map(|value| value.capacity()).sum::<usize>()
}

pub(super) fn estimate_arc_usize_vec_bytes(values: &Arc<Vec<usize>>) -> usize {
    std::mem::size_of::<Vec<usize>>() + values.capacity() * std::mem::size_of::<usize>()
}

pub(super) fn estimate_arc_wrapped_line_map_bytes(values: &Arc<Vec<WrappedLineMap>>) -> usize {
    std::mem::size_of::<Vec<WrappedLineMap>>()
        + values.capacity() * std::mem::size_of::<WrappedLineMap>()
}

fn estimate_copy_target_kind_bytes(kind: &CopyTargetKind) -> usize {
    match kind {
        CopyTargetKind::CodeBlock { language } => {
            language.as_ref().map(|value| value.capacity()).unwrap_or(0)
        }
        CopyTargetKind::Blockquote => 0,
        CopyTargetKind::Math { .. } => 0,
        CopyTargetKind::Error => 0,
        CopyTargetKind::ToolOutput => 0,
    }
}

pub(super) fn estimate_copy_targets_bytes(values: &Vec<CopyTarget>) -> usize {
    values
        .iter()
        .map(|target| estimate_copy_target_kind_bytes(&target.kind) + target.content.capacity())
        .sum::<usize>()
        + values.capacity() * std::mem::size_of::<CopyTarget>()
}

pub(super) fn estimate_edit_tool_ranges_bytes(values: &Vec<EditToolRange>) -> usize {
    values
        .iter()
        .map(|range| range.file_path.capacity())
        .sum::<usize>()
        + values.capacity() * std::mem::size_of::<EditToolRange>()
}

pub(super) fn estimate_string_vec_bytes(values: &Vec<String>) -> usize {
    values.iter().map(|value| value.capacity()).sum::<usize>()
        + values.capacity() * std::mem::size_of::<String>()
}

pub(super) fn estimate_image_regions_bytes(values: &Vec<ImageRegion>) -> usize {
    values.capacity() * std::mem::size_of::<ImageRegion>()
}

pub(super) fn estimate_usize_vec_bytes(values: &Vec<usize>) -> usize {
    values.capacity() * std::mem::size_of::<usize>()
}

pub(in crate::tui::ui) fn diagnostic_aux_profile<'a>(
    values: impl Iterator<Item = (usize, usize, &'a Vec<String>)>,
    order_entries_count: usize,
) -> serde_json::Value {
    let mut seen = std::collections::HashSet::new();
    let mut entries_count = 0;
    let mut bytes = 0;
    for (pointer, inline_bytes, lines) in values {
        entries_count += 1;
        if seen.insert(pointer) {
            bytes +=
                2 * std::mem::size_of::<usize>() + inline_bytes + estimate_string_vec_bytes(lines);
        }
    }
    serde_json::json!({"entries_count": entries_count, "unique_values_count": seen.len(),
        "order_entries_count": order_entries_count, "unique_prepared_bytes": bytes})
}
