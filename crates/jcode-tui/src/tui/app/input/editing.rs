// Purpose: Insert, cut or clear draft text and expand collapsed pastes during edits.
// Invariants: Replace selections in a single undo step and keep attachment positions aligned with byte edits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_reports.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// └── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/newline.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_editing.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
use super::*;

pub(in crate::tui::app) fn cut_input_line_to_clipboard(app: &mut App) -> bool {
    cut_input_line_to_clipboard_with(app, super::super::copy_to_clipboard)
}

pub(in crate::tui::app) fn cut_input_line_to_clipboard_with<F>(
    app: &mut App,
    mut copy_text: F,
) -> bool
where
    F: FnMut(&str) -> bool,
{
    if app.input.is_empty() {
        return false;
    }

    if !copy_text(&app.input) {
        app.set_status_notice("Failed to copy input line");
        return false;
    }

    app.remember_input_undo_state();
    app.input.clear();
    app.pending_images.clear();
    app.input_image_markers = Default::default();
    app.pasted_contents.clear();
    app.cursor_pos = 0;
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    app.set_status_notice("✂ Cut input line");
    true
}

pub(in crate::tui::app) fn insert_input_text(app: &mut App, text: &str) {
    insert_input_text_with_undo(app, text, false, None);
}

pub(super) fn insert_input_text_with_undo(
    app: &mut App,
    text: &str,
    typed: bool,
    pasted_content: Option<String>,
) {
    if text.is_empty() {
        return;
    }

    // Filter framed replies before any composer, marker, undo or render state
    // can observe them. Incomplete frames live only in the bounded parser.
    let filtered = app.terminal_reply_filter.filter(text);
    let sanitized = strip_terminal_control_sequences(&filtered);
    let text: &str = &sanitized;
    if text.is_empty() {
        return;
    }

    // Composer insertions should behave the same in local and remote modes.
    // Unless the user explicitly enabled typing scroll lock, beginning or
    // continuing a draft resumes tail-follow before the input height can change.
    // Keeping this at the shared insertion boundary also covers paste and
    // Shift+Enter, rather than relying on individual key dispatchers to remember
    // to reconcile the transcript viewport.
    app.follow_chat_bottom_for_typing();
    app.ensure_input_image_markers();

    // Typing or pasting over a composer selection replaces it. Record a single
    // undo step for the whole replacement so one Ctrl+Z restores the original.
    let replaced_selection = app.replace_input_selection_for_insert();

    let at_end = app.cursor_pos == app.input.len();

    // A habitual space typed after an auto-inserted picker separator would
    // only add noise. Swallow it so command + space + filter still produces
    // a single separator.
    if !replaced_selection
        && text == " "
        && at_end
        && matches!(app.input.trim_start(), "/login " | "/model " | "/models ")
    {
        app.input_typing_undo = None;
        return;
    }

    let typing = typed && !text.chars().any(char::is_whitespace);
    let same_burst = typing
        && app.input_typing_undo.is_some_and(|(last, end)| {
            end == app.cursor_pos && last.elapsed() < Duration::from_secs(1)
        });
    if !replaced_selection && !same_burst {
        app.remember_input_undo_state();
    }

    expand_paste_for_edit(app);
    if pasted_content.is_none() {
        expand_paste_for_literal_insert(app, text);
    }
    // A newer collapsed paste maps to the last matching label. If that would
    // claim existing text after the caret, keep the new paste expanded instead.
    let full_paste = pasted_content
        .as_deref()
        .filter(|_| app.input[app.cursor_pos..].contains(text));
    let collapsed = full_paste.is_none();
    let text = if let Some(content) = full_paste {
        let spans = paste_placeholder_spans(&app.pasted_contents, &app.input);
        if spans
            .iter()
            .any(|&(start, end, _)| content.contains(&app.input[start..end]))
        {
            expand_paste_spans(app, &spans, app.cursor_pos);
        }
        content
    } else {
        text
    };

    // After a picker command is fully typed (or completed without a trailing
    // space), the next printable character starts its filter. Insert the
    // separator instead of extending the command token and closing the picker.
    if at_end
        && matches!(app.input.trim_start(), "/login" | "/model" | "/models")
        && !text.starts_with(char::is_whitespace)
    {
        app.input.push(' ');
        app.cursor_pos = app.input.len();
    }

    let at = app.cursor_pos;
    app.input.insert_str(at, text);
    app.cursor_pos += text.len();
    app.input_images_inserted(at, text.len(), None);

    // Typing the final command character immediately arms picker filtering.
    // Without this, users can keep typing the command token or press Enter
    // without realizing the visible picker is ready to filter.
    if app.cursor_pos == app.input.len()
        && matches!(app.input.trim_start(), "/login" | "/model" | "/models")
    {
        app.input.push(' ');
        app.cursor_pos = app.input.len();
    }

    app.input_typing_undo = typing.then_some((Instant::now(), app.cursor_pos));

    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    if collapsed && let Some(content) = pasted_content {
        app.pasted_contents.push(content);
    }
}

pub(in crate::tui::app) fn handle_text_input(app: &mut App, text: &str) -> bool {
    if app.append_ssh_login_input(text) {
        return true;
    }
    if text.is_empty() {
        return false;
    }

    if app.terminal_reply_filter.is_pending() || text.contains(['\x1b', '\u{9d}']) {
        // Terminal digits must not activate empty-composer suggestion hotkeys.
        insert_input_text_with_undo(app, text, true, None);
        return true;
    }
    let onboarding_suggestions = matches!(
        app.onboarding_phase(),
        Some(crate::tui::app::onboarding_flow::OnboardingPhase::Suggestions)
    );
    if app.input.is_empty()
        && !app.is_processing
        && (app.display_messages.is_empty() || onboarding_suggestions)
    {
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some(digit) = c.to_digit(10)
        {
            let suggestions = app.suggestion_prompts();
            let idx = digit as usize;
            if idx >= 1 && idx <= suggestions.len() {
                let (_label, prompt) = &suggestions[idx - 1];
                if !prompt.starts_with('/') {
                    app.remember_input_undo_state();
                    app.input = prompt.clone();
                    app.cursor_pos = app.input.len();
                    app.follow_chat_bottom_for_typing();
                    app.submit_input();
                    return true;
                }
            }
        }
    }

    insert_input_text_with_undo(app, text, true, None);
    // A key stream may still be receiving the rest of a multi-file drop. Do not
    // strip quoting from a verified non-image prefix until submission, otherwise
    // later paths make its now-unquoted spaces ambiguous.
    attach_dropped_images(app);
    true
}

pub(in crate::tui::app) fn clear_input_for_escape(app: &mut App) {
    let had_input = !app.input.is_empty();
    if had_input {
        app.remember_input_undo_state();
    }
    app.input.clear();
    app.pending_images.clear();
    app.input_image_markers = Default::default();
    app.cursor_pos = 0;
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
    if had_input {
        app.set_status_notice("Input cleared - Ctrl+Z to restore");
    }
}

pub(super) fn expand_matching_paste(app: &mut App, text: &str) -> bool {
    let Some(content_index) = app
        .pasted_contents
        .iter()
        .rposition(|content| content == text)
    else {
        return false;
    };
    let Some((start, _, _)) = paste_placeholder_spans(&app.pasted_contents, &app.input)
        .into_iter()
        .find(|&(_, _, index)| index == content_index)
    else {
        return false;
    };
    app.follow_chat_bottom_for_typing();
    app.remember_input_undo_state();
    expand_paste_at(app, start, text);
    true
}

pub(in crate::tui::app) fn expand_paste_for_literal_insert(app: &mut App, text: &str) {
    let spans = paste_placeholder_spans(&app.pasted_contents, &app.input);
    if spans.is_empty() {
        return;
    }
    let mut proposed = app.input.clone();
    proposed.insert_str(app.cursor_pos, text);
    let expected: Vec<_> = spans
        .iter()
        .map(|&(start, end, index)| {
            let shift = if start >= app.cursor_pos {
                text.len()
            } else {
                0
            };
            (start + shift, end + shift, index)
        })
        .collect();
    if paste_placeholder_spans(&app.pasted_contents, &proposed) != expected {
        expand_paste_spans(app, &spans, app.cursor_pos);
    }
}

fn expand_paste_at(app: &mut App, start: usize, text: &str) {
    let spans = paste_placeholder_spans(&app.pasted_contents, &app.input);
    if spans.iter().any(|&(other, _, index)| {
        other != start && text.contains(paste_placeholder(&app.pasted_contents[index]).as_str())
    }) {
        // Expose colliding payloads together, before literal labels can claim them.
        expand_paste_spans(app, &spans, start + paste_placeholder(text).len());
    } else {
        app.remove_input_range(start, start + paste_placeholder(text).len());
        let start = app.cursor_pos;
        app.input.insert_str(start, text);
        app.input_images_inserted(start, text.len(), None);
        app.cursor_pos = start + text.len();
    }
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
}

pub(in crate::tui::app) fn expand_paste_for_edit(app: &mut App) {
    if let Some((start, _, index)) = paste_placeholder_spans(&app.pasted_contents, &app.input)
        .into_iter()
        .find(|&(start, end, _)| start < app.cursor_pos && app.cursor_pos < end)
    {
        let text = app.pasted_contents[index].clone();
        expand_paste_at(app, start, &text);
    }
}
