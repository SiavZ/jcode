// Purpose: Stage messages and commands, swap drafts for execution and recall pending work.
// Invariants: Keep queued commands separate and restore displaced attachments and paste contents.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// └── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/clear_ack.rs
// └── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
use super::*;

pub(in crate::tui::app) fn queue_message(app: &mut App) {
    let prepared = take_prepared_input(app);
    stage_queued_input(app, prepared);
}

/// Remember that a person typed this prompt, until it is sent.
pub(in crate::tui::app) fn note_typed_prompt(app: &mut App, prompt: &str) {
    if !app.typed_prompts.iter().any(|typed| typed == prompt) {
        app.typed_prompts.push(prompt.to_string());
    }
}

/// A batch with a typed prompt in it counts as typed when sent as `combined`.
pub(in crate::tui::app) fn note_typed_batch(app: &mut App, prompts: &[String], combined: &str) {
    if prompts
        .iter()
        .any(|prompt| app.typed_prompts.contains(prompt))
    {
        app.typed_prompts.retain(|typed| !prompts.contains(typed));
        note_typed_prompt(app, combined);
    }
}

pub(in crate::tui::app) fn stage_queued_input(app: &mut App, prepared: PreparedInput) {
    note_typed_prompt(app, &prepared.expanded);
    stage_queued_payload(app, prepared.expanded, prepared.images);
}

/// Queued text is transport text without owned markers (44a05e5f73), so no
/// marker numbers shift here; the attachments stay one flat list.
pub(in crate::tui::app) fn stage_queued_payload(
    app: &mut App,
    text: String,
    images: Vec<(String, String)>,
) {
    app.queued_messages.push(text);
    app.queued_message_images.extend(images);
}

/// Put a prompt ahead of the queue, with its attachments ahead of theirs.
pub(in crate::tui::app) fn prepend_queued_payload(
    app: &mut App,
    text: String,
    mut images: Vec<(String, String)>,
) {
    app.queued_messages.insert(0, text);
    images.append(&mut app.queued_message_images);
    app.queued_message_images = images;
}

/// Move every unsent prompt into the queue in dispatch order (pending soft
/// interrupts, the interleave, then queued prompts), each with its attachments.
pub(in crate::tui::app) fn gather_pending_prompts(app: &mut App) {
    if let Some(message) = app.interleave_message.take() {
        let images = std::mem::take(&mut app.interleave_images);
        // An image-only prompt has empty transport text but is still a prompt.
        if !message.trim().is_empty() || !images.is_empty() {
            prepend_queued_payload(app, message, images);
        }
    }
    let mut interrupts = Vec::new();
    while !app.pending_soft_interrupts.is_empty() {
        interrupts.push(app.remove_pending_soft_interrupt(0));
    }
    app.pending_soft_interrupt_requests.clear();
    for (text, images) in interrupts.into_iter().rev() {
        prepend_queued_payload(app, text, images);
    }
}

/// True for composer text that runs as a client command rather than a prompt:
/// a slash command (`/compact`) or an input-line shell command (`!ls`).
pub(in crate::tui::app) fn is_queueable_command_input(input: &str) -> bool {
    let trimmed = input.trim();
    trimmed.starts_with('/') || extract_input_shell_command(trimmed).is_some()
}

/// Ctrl+Enter on a slash or shell command while a turn is running: hold the
/// command and run it as a real command once the turn ends, instead of
/// running it now. Returns true when the command was queued.
pub(in crate::tui::app) fn try_queue_command(app: &mut App) -> bool {
    promote_dropped_images(app);
    if !app.is_processing() || !is_queueable_command_input(&app.input) {
        return false;
    }
    // The command's attachments leave with it, so a later prompt cannot send them.
    let prepared = take_prepared_input(app);
    app.reset_tab_completion();
    // Close any picker preview the command text opened (e.g. `/model`).
    crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(app);
    let command = prepared.expanded.trim().to_string();
    app.set_status_notice(format!("Queued {} to run after this turn", command));
    app.queued_commands.push(command);
    app.queued_command_attachments.push(prepared.images);
    true
}

/// The composer state a queued command temporarily displaces while it runs.
pub(in crate::tui::app) struct ComposerDraft {
    input: String,
    cursor_pos: usize,
    pending_images: Vec<(String, String)>,
    image_markers: super::super::input_images::InputImageMarkers,
    pasted_contents: Vec<String>,
}

/// Put `command` in the composer so the normal Enter path can run it,
/// returning whatever the user was drafting so it can be restored afterwards.
pub(in crate::tui::app) fn swap_in_queued_command(app: &mut App, command: String) -> ComposerDraft {
    app.set_status_notice(format!("Running queued {}", command));
    // The command runs with the attachments queued with it, never the draft's.
    let images = if app.queued_command_attachments.is_empty() {
        Vec::new()
    } else {
        app.queued_command_attachments.remove(0)
    };
    let draft = ComposerDraft {
        input: std::mem::replace(&mut app.input, command),
        cursor_pos: app.cursor_pos,
        pending_images: std::mem::replace(&mut app.pending_images, images),
        image_markers: std::mem::take(&mut app.input_image_markers),
        pasted_contents: std::mem::take(&mut app.pasted_contents),
    };
    app.cursor_pos = app.input.len();
    draft
}

/// Restore the user's draft after a queued command ran. A command that left
/// its own text in the composer (e.g. one that pre-fills input) wins; the
/// draft then goes to prompt history so Up recalls it instead of losing it.
pub(in crate::tui::app) fn restore_composer_draft(app: &mut App, draft: ComposerDraft) {
    if draft.input.is_empty() && draft.pending_images.is_empty() {
        return;
    }
    if app.input.is_empty() {
        app.input = draft.input;
        app.cursor_pos = draft.cursor_pos.min(app.input.len());
        app.pending_images = draft.pending_images;
        app.input_image_markers = draft.image_markers;
        app.ensure_input_image_markers();
        app.pasted_contents = draft.pasted_contents;
        crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(app);
    } else {
        let expanded = expand_paste_placeholders_with(&draft.pasted_contents, &draft.input);
        app.record_prompt_history(&expanded);
        app.pending_images.extend(draft.pending_images);
        app.ensure_input_image_markers();
    }
}

/// Run commands queued with Ctrl+Enter in a local (non-remote) session. Stops
/// as soon as one starts a turn; the rest wait for that turn to end.
pub(in crate::tui::app) fn run_queued_commands_local(app: &mut App) {
    while !app.is_processing
        && !app.cloud_handoff_blocks_work()
        && !app.pending_turn
        && !app.should_quit
        && !app.queued_commands.is_empty()
    {
        let command = app.queued_commands.remove(0);
        let draft = swap_in_queued_command(app, command);
        crate::tui::app::input::ComposerHooks::submit_input(app);
        restore_composer_draft(app, draft);
    }
}

pub(in crate::tui::app) fn retrieve_pending_message_for_edit(app: &mut App) -> bool {
    if !app.input.is_empty() {
        return false;
    }

    gather_pending_prompts(app);
    let parts = std::mem::take(&mut app.queued_messages);
    if !parts.is_empty() {
        app.pending_images.append(&mut app.queued_message_images);
        if !app.has_queued_followups() {
            app.pending_queued_dispatch = false;
        }
        app.input = parts.join("\n\n");
        app.cursor_pos = app.input.len();
        app.ensure_input_image_markers();
        let count = parts.len();
        app.set_status_notice(format!(
            "Retrieved {} pending message{} for editing",
            count,
            if count == 1 { "" } else { "s" }
        ));
    } else if let Some(command) = app.queued_commands.pop() {
        // Commands are recalled one at a time (newest first): joining several
        // would turn them into a single malformed command.
        if let Some(images) = app.queued_command_attachments.pop() {
            app.pending_images.extend(images);
        }
        app.input = command;
        app.cursor_pos = app.input.len();
        app.ensure_input_image_markers();
        crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(app);
        app.set_status_notice("Retrieved queued command for editing");
        return true;
    }
    !parts.is_empty()
}

pub(in crate::tui::app) fn send_action(app: &App, alternate_shortcut: bool) -> SendAction {
    // Route through the submission guard rather than consuming this draft
    // into an interleave slot that turn completion would clear.
    if app.cloud_handoff_blocks_work() {
        return SendAction::Submit;
    }
    if app.pending_login.is_some() {
        return SendAction::Submit;
    }
    if !app.is_processing {
        return SendAction::Submit;
    }
    if app.input.trim().starts_with('/') || app.input.trim().starts_with('!') {
        return SendAction::Submit;
    }
    if alternate_shortcut {
        if app.queue_mode {
            SendAction::Interleave
        } else {
            SendAction::Queue
        }
    } else if app.queue_mode {
        SendAction::Queue
    } else {
        SendAction::Interleave
    }
}

pub(in crate::tui::app) fn stage_local_interleave(
    app: &mut App,
    content: String,
    images: Vec<(String, String)>,
) {
    app.interleave_message = Some(content);
    app.interleave_images = images;
    app.set_status_notice("⏭ Sending now (interleave)");
}
