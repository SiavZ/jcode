// Purpose: Track typed selections, repeated clicks and keyboard range editing.
// Invariants: Reject stale anchors after draft changes and keep endpoints on character boundaries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input/word_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_selection/state.rs
// ├── crates/jcode-tui/src/tui/app/input_selection/tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_selection/tests.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// └── crates/jcode-tui/src/tui/app/tui_state.rs
//! Editable text selection in the prompt composer (input box).
//!
//! The selection is stored as a byte-offset anchor into `App::input`; the
//! other end is always the caret (`App::cursor_pos`), the same model every
//! native text field uses. Mouse drags over the composer still run through
//! the shared copy-selection machinery (issue #430), which mirrors its points
//! into this anchor/caret pair, so there is exactly one composer selection.

use super::App;
use crossterm::event::{KeyCode, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

/// Byte range of the word (or whitespace / punctuation run) under `byte`.
///
/// Words are unicode alphanumerics plus `_`. Whitespace and punctuation runs
/// select as a unit, so a double-click on the gap between words selects the
/// gap. A position at the end of a line resolves to the character before it.
/// Newlines are never selected. Both ends are on char boundaries.
pub(crate) fn word_range_at(text: &str, byte: usize) -> Option<(usize, usize)> {
    let mut pos = super::input::floor_char_boundary(text, byte);
    let at = |pos: usize| text[pos..].chars().next();
    if at(pos).is_none_or(|c| c == '\n') {
        // End of text or end of a line: use the previous char on this line.
        let prev = text[..pos].chars().next_back()?;
        if prev == '\n' {
            return None;
        }
        pos -= prev.len_utf8();
    }
    let class = char_class(at(pos)?);
    let same = |c: char| c != '\n' && char_class(c) == class;

    let mut start = pos;
    for c in text[..pos].chars().rev() {
        if !same(c) {
            break;
        }
        start -= c.len_utf8();
    }
    let mut end = pos;
    for c in text[pos..].chars() {
        if !same(c) {
            break;
        }
        end += c.len_utf8();
    }
    Some((start, end))
}

/// Byte range of the logical line containing `byte`, excluding its newline.
pub(crate) fn line_range_at(text: &str, byte: usize) -> (usize, usize) {
    let pos = super::input::floor_char_boundary(text, byte);
    let start = text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[pos..]
        .find('\n')
        .map(|i| pos + i)
        .unwrap_or(text.len());
    (start, end)
}

mod state;
pub(crate) use state::{ClickCounter, InputSelectionAnchor};

fn draft_fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl App {
    /// Anchor byte of a selection that still belongs to the current draft.
    fn valid_input_selection_anchor(&self) -> Option<usize> {
        let anchor = self.input_selection_anchor?;
        (anchor.byte <= self.input.len()
            && self.input.is_char_boundary(anchor.byte)
            && anchor.draft == draft_fingerprint(&self.input))
        .then_some(anchor.byte)
    }

    /// The active composer selection as an ordered, non-empty byte range.
    pub(crate) fn input_selection(&self) -> Option<(usize, usize)> {
        let anchor = self.valid_input_selection_anchor()?;
        let head = super::input::floor_char_boundary(&self.input, self.cursor_pos);
        (anchor != head).then(|| (anchor.min(head), anchor.max(head)))
    }

    pub(crate) fn clear_input_selection(&mut self) {
        self.input_selection_anchor = None;
    }

    /// Select `anchor..head`, leaving the caret at `head`. Both ends snap to
    /// char boundaries.
    pub(crate) fn set_input_selection(&mut self, anchor: usize, head: usize) {
        let anchor = super::input::floor_char_boundary(&self.input, anchor);
        let head = super::input::floor_char_boundary(&self.input, head);
        self.cursor_pos = head;
        self.input_selection_anchor = (anchor != head).then(|| InputSelectionAnchor {
            byte: anchor,
            draft: draft_fingerprint(&self.input),
        });
    }

    /// Resolve the composer selection before inserting something at the
    /// caret: the selected text is removed (recording one undo step) and the
    /// anchor is dropped either way. Returns true when an undo step was
    /// recorded, so the caller must not record another for the same edit.
    pub(crate) fn replace_input_selection_for_insert(&mut self) -> bool {
        let replaced = if let Some((start, end)) = self.input_selection() {
            self.remember_input_undo_state();
            self.remove_input_range(start, end);
            true
        } else {
            false
        };
        self.clear_input_selection();
        replaced
    }

    pub(crate) fn input_selection_text(&self) -> Option<String> {
        let (start, end) = self.input_selection()?;
        Some(self.input[start..end].to_string())
    }

    /// Remove the selected text (recording one undo step) and leave the caret
    /// where it was. Returns the removed text.
    pub(crate) fn delete_input_selection(&mut self) -> Option<String> {
        let (start, end) = self.input_selection()?;
        self.remember_input_undo_state();
        let removed = self.remove_input_range(start, end);
        self.input_selection_anchor = None;
        self.reset_tab_completion();
        crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(self);
        Some(removed)
    }

    /// Refuse to put a masked API key on the clipboard, like a password field.
    /// Same rule as the composer mask in `ui_input/composer_rendering.rs`.
    pub(in crate::tui::app) fn refuse_masked_input_copy(&mut self) -> bool {
        let masked = crate::tui::TuiState::login_input_is_secret(self)
            && !self.input.trim_start().starts_with('/');
        if masked {
            self.set_status_notice("Copy is off while the API key is hidden");
        }
        masked
    }

    fn copy_input_selection(&mut self) -> bool {
        let Some(text) = self.input_selection_text() else {
            return false;
        };
        if self.refuse_masked_input_copy() {
            return true;
        }
        if super::copy_to_clipboard(&text) {
            self.set_status_notice("Copied selection");
        } else {
            self.set_status_notice("Failed to copy selection");
        }
        true
    }

    fn cut_input_selection(&mut self) -> bool {
        let Some(text) = self.input_selection_text() else {
            return false;
        };
        if self.refuse_masked_input_copy() {
            return true;
        }
        if !super::copy_to_clipboard(&text) {
            self.set_status_notice("Failed to copy selection");
            return true;
        }
        self.delete_input_selection();
        self.set_status_notice("✂ Cut selection");
        true
    }

    /// Move the caret to `head`, extending (or starting) a selection anchored
    /// at the current caret.
    fn extend_input_selection_to(&mut self, head: usize) {
        let anchor = self
            .input_selection()
            .and(self.valid_input_selection_anchor())
            .unwrap_or(self.cursor_pos.min(self.input.len()));
        self.set_input_selection(anchor, head);
    }

    /// Mirror a mouse drag over the composer (tracked by the shared
    /// copy-selection machinery) into the editable composer selection, so the
    /// dragged text can be cut, deleted, or typed over. On release the copy
    /// points are dropped: from then on the composer selection is the only
    /// selection over the composer and the only one drawn there.
    pub(super) fn mirror_input_copy_selection(&mut self, kind: crossterm::event::MouseEventKind) {
        use crossterm::event::{MouseButton, MouseEventKind};
        if self.copy_selection_mode
            || !matches!(
                kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            )
        {
            return;
        }
        let (Some(anchor), Some(cursor)) = (self.copy_selection_anchor, self.copy_selection_cursor)
        else {
            return;
        };
        let input_pane = crate::tui::CopySelectionPane::Input;
        if anchor.pane != input_pane || cursor.pane != input_pane {
            return;
        }
        let to_byte = |point| crate::tui::ui::input_byte_offset_for_copy_point(&self.input, point);
        if let (Some(anchor), Some(head)) = (to_byte(anchor), to_byte(cursor)) {
            self.set_input_selection(anchor, head);
            self.reset_tab_completion();
        }
        if matches!(kind, MouseEventKind::Up(_)) {
            self.copy_selection_anchor = None;
            self.copy_selection_cursor = None;
            self.copy_selection_goal_column = None;
        }
    }

    /// Mouse press in the composer at byte `pos` (the char under the pointer)
    /// with the derived click count. Returns true when it made a selection.
    pub(super) fn select_input_for_click(&mut self, pos: usize, clicks: u8) -> bool {
        let range = match clicks {
            2 => word_range_at(&self.input, pos),
            3 => Some(line_range_at(&self.input, pos)),
            _ => None,
        };
        match range {
            Some((start, end)) if start < end => {
                self.set_input_selection(start, end);
                true
            }
            _ => false,
        }
    }
}

/// Keys that act on (or extend) the composer selection. Runs ahead of the
/// ordinary shortcut handlers in both the local and remote key paths. Returns
/// true when the key was consumed.
///
/// With a selection active:
/// - Ctrl/Cmd+C copies it (instead of clearing the input or quitting).
/// - Ctrl/Cmd+X cuts it (instead of cutting the whole line).
/// - Backspace/Delete remove it.
/// - Left/Right collapse it to its start/end; Esc drops it.
/// - Printable text, Shift/Alt+Enter and paste chords fall through and replace
///   it at the shared insertion boundary (`insert_input_text`).
/// - Any other key drops the selection and then runs as usual.
///
/// Shift+Left/Right/Home/End extend (or start) a selection at any time.
pub(super) fn handle_input_selection_key(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> bool {
    if matches!(code, KeyCode::Modifier(_)) {
        return false;
    }

    if modifiers == KeyModifiers::SHIFT
        && !app.input.is_empty()
        && !app.diff_pane_focus
        && !app.diagram_focus
    {
        let cursor = app.cursor_pos.min(app.input.len());
        let head = match code {
            KeyCode::Left => Some(crate::tui::core::prev_char_boundary(&app.input, cursor)),
            KeyCode::Right => Some(crate::tui::core::next_char_boundary(&app.input, cursor)),
            KeyCode::Home => Some(0),
            KeyCode::End => Some(app.input.len()),
            _ => None,
        };
        if let Some(head) = head {
            app.extend_input_selection_to(head);
            app.reset_tab_completion();
            return true;
        }
    }

    let Some((start, end)) = app.input_selection() else {
        app.input_selection_anchor = None;
        return false;
    };

    let command = modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
        && !modifiers.contains(KeyModifiers::ALT);
    match code {
        KeyCode::Char('c' | 'C') if command => app.copy_input_selection(),
        KeyCode::Char('x' | 'X') if command => app.cut_input_selection(),
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('\u{7f}')
            if !modifiers.contains(KeyModifiers::SHIFT) =>
        {
            app.delete_input_selection();
            true
        }
        KeyCode::Left if modifiers.is_empty() => {
            app.clear_input_selection();
            app.cursor_pos = start;
            true
        }
        KeyCode::Right if modifiers.is_empty() => {
            app.clear_input_selection();
            app.cursor_pos = end;
            true
        }
        KeyCode::Esc => {
            // First Esc drops the selection. While a turn is running, let the
            // same press still reach the interrupt handler.
            app.clear_input_selection();
            !app.is_processing
        }
        // These replace the selection at the insertion boundary.
        KeyCode::Enter if modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => false,
        KeyCode::Char('v' | 'V')
            if modifiers.intersects(
                KeyModifiers::CONTROL
                    | KeyModifiers::ALT
                    | KeyModifiers::SUPER
                    | KeyModifiers::META,
            ) =>
        {
            false
        }
        _ if super::input::text_input_for_key(code, modifiers).is_some() => false,
        _ => {
            app.clear_input_selection();
            false
        }
    }
}

#[cfg(test)]
mod tests;
