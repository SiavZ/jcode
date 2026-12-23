// Purpose: Prepare a bounded transcript preview for the preparation tests.
// Invariants: Test builds only.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/history_preview.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/preview_fallback.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_message_rendering.rs
// └── external: std [test]
use super::*;

/// Render saved history through the live dispatcher and wrapping pipeline.
/// No active App is borrowed: expansion state, images and in-flight swarm work
/// from the session behind the picker must never leak into this transcript.
#[cfg(test)]
pub(crate) fn prepare_history_preview(
    messages: &[DisplayMessage],
    hidden_prompts: usize,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
) -> PreparedMessages {
    prepare_history_preview_bounded(messages, hidden_prompts, width, diff_mode, None)
        .unwrap_or_else(|| preview_fallback::unavailable(width))
}

/// Choose scrollbar width without fully rendering overflowing history twice.
/// The budget excludes caller-owned header and padding rows. The flag is the
/// wide layout's strict overflow decision, not a second narrow-layout decision.
#[cfg(test)]
pub(crate) fn prepare_history_preview_for_viewport(
    messages: &[DisplayMessage],
    hidden_prompts: usize,
    wide_width: u16,
    narrow_width: u16,
    diff_mode: crate::config::DiffDisplayMode,
    max_body_rows: usize,
) -> (PreparedMessages, bool) {
    if wide_width == narrow_width {
        let prepared = prepare_history_preview(messages, hidden_prompts, wide_width, diff_mode);
        let overflow = prepared.wrapped_lines.len() > max_body_rows;
        return (prepared, overflow);
    }
    if let Some(wide) = prepare_history_preview_bounded(
        messages,
        hidden_prompts,
        wide_width,
        diff_mode,
        Some(max_body_rows),
    ) && wide.wrapped_lines.len() <= max_body_rows
    {
        return (wide, false);
    }
    (
        prepare_history_preview(messages, hidden_prompts, narrow_width, diff_mode),
        true,
    )
}

#[cfg(test)]
pub(super) fn prepare_history_preview_bounded(
    messages: &[DisplayMessage],
    hidden_prompts: usize,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
    max_body_rows: Option<usize>,
) -> Option<PreparedMessages> {
    markdown::with_center_code_blocks(false, || {
        let ctx = BodyRenderCtx {
            app: None,
            diff_mode,
            width,
            centered: false,
            prompt_number_offset: hidden_prompts,
            total_prompts: messages
                .iter()
                .filter(|msg| msg.effective_role() == "user")
                .count(),
            pending_count: 0,
            anchored_images: Arc::new(Default::default()),
            inline_images_visible: false,
            messages,
            swarm_members: Vec::new(),
        };
        let mut acc = BodyAcc::default();
        for (idx, msg) in messages.iter().enumerate() {
            render_message_into(&ctx, &mut acc, msg, idx);
            // Wrapping preserves at least one row per input line, including
            // blanks and zero-width viewports. Equality may still fit.
            if max_body_rows.is_some_and(|budget| acc.lines.len() > budget) {
                return None;
            }
        }
        Some(acc.wrap(width))
    })
}
