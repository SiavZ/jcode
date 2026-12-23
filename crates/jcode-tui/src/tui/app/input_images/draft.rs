// Purpose: Capture transport and routing forms of a prompt and restore prior edits.
// Invariants: Reset terminal reply state and preserve the original draft and image provenance for retry.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// └── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_editing.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
use super::*;

impl super::super::input::PreparedInput {
    pub(in crate::tui::app) fn routing_input(&self) -> &str {
        self.routing_input.as_deref().unwrap_or(&self.raw_input)
    }
}

pub(in crate::tui::app) fn take_prepared_input(
    app: &mut App,
) -> super::super::input::PreparedInput {
    app.terminal_reply_filter.reset();
    // Implicit restore markers must not change the user's command intent.
    let mut routing_input =
        super::super::input::expand_paste_placeholders_with(&app.pasted_contents, &app.input);
    if super::super::input::promote_dropped_images(app) {
        routing_input =
            super::super::input::expand_paste_placeholders_with(&app.pasted_contents, &app.input);
    }
    app.ensure_input_image_markers();
    let transport_text = app.input_without_owned_image_markers();
    let image_markers = std::mem::take(&mut app.input_image_markers);
    let raw_input = std::mem::take(&mut app.input);
    app.record_prompt_history(&raw_input);
    let expanded = super::super::input::expand_paste_placeholders(app, &transport_text);
    let routing_input = Some(routing_input);
    let pasted_contents = std::mem::take(&mut app.pasted_contents);
    let images = std::mem::take(&mut app.pending_images);
    app.cursor_pos = 0;
    app.clear_input_undo_history();
    super::super::input::PreparedInput {
        raw_input,
        expanded,
        images,
        image_markers,
        routing_input,
        pasted_contents,
    }
}

impl App {
    pub(in crate::tui::app) fn undo_input_change(&mut self) {
        self.terminal_reply_filter.reset();
        let depth = self.input_undo_stack.len();
        self.input_selection_anchor = None;
        self.input_typing_undo = None;
        if let Some(mut draft) = self.input_undo_stack.pop() {
            let image_count = self.input_undo_image_counts.pop();
            // A history jump's saved draft is stale after restoring an edit.
            self.history_draft = None;
            if self
                .cleared_draft_images
                .last()
                .is_some_and(|(at, _)| *at == depth)
                && let Some((_, images)) = self.cleared_draft_images.pop()
            {
                draft.2 = Arc::new(images);
            } else if let Some(count) = image_count {
                Arc::make_mut(&mut draft.2).truncate(count);
            }
            self.restore_input_draft(draft);
            self.reset_tab_completion();
            crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(self);
            self.set_status_notice("↶ Input restored");
        } else {
            self.set_status_notice("Nothing to undo");
        }
    }
}
impl super::super::input::PreparedInput {
    pub(in crate::tui::app) fn expanded_raw_input(&self) -> String {
        let mut text = self.raw_input.clone();
        if self.image_markers.text == text {
            for &(start, end, _) in self.image_markers.spans.iter().rev() {
                if text.get(start..end).is_some() {
                    text.replace_range(start..end, "");
                }
            }
        }
        super::super::input::expand_paste_placeholders_with(&self.pasted_contents, &text)
    }
}
