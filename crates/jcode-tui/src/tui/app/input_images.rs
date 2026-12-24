// Purpose: Maintain owned image spans, paste labels and undo snapshots through draft edits.
// Invariants: Never infer ownership from literal marker text and expand surviving pastes on label collisions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input/word_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// └── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/newline.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/restore.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_retry_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_terminal_retry_tests.rs
//! Explicit ownership of composer attachment markers, independent of literal text.
use super::App;
// Aliased: the child module `attachment` below holds `attach_image`.
use crate::tui::attachment as media;
use std::sync::Arc;

mod attachment;
mod draft;
pub(super) use attachment::attach_image;
pub(super) use draft::take_prepared_input;
mod draft_types;
pub(super) use draft_types::{InputImageMarkers, InputUndoSnapshot, PreparedInput};

fn owned_marker_matches(text: Option<&str>, images: &[(String, String)], number: usize) -> bool {
    let Some((media_type, _)) = number.checked_sub(1).and_then(|index| images.get(index)) else {
        return false;
    };
    let marker = media::marker(media_type, number);
    text.is_some_and(|text| text == marker || text.strip_prefix(' ') == Some(marker.as_str()))
}

/// Recovered payloads have no span metadata. Prefix fresh owned markers so an
/// image prompt starting with a slash or bang remains a prompt on resubmission.
pub(super) fn draft_for_payload(text: String, images: Vec<(String, String)>) -> InputUndoSnapshot {
    let mut visible = String::new();
    let mut markers = InputImageMarkers::default();
    for (index, (media_type, _)) in images.iter().enumerate() {
        let number = index + 1;
        let start = visible.len();
        if number > 1 {
            visible.push(' ');
        }
        visible.push_str(&media::marker(media_type, number));
        markers.spans.push((start, visible.len(), number));
    }
    visible.push_str(&text);
    markers.text.clone_from(&visible);
    let cursor = visible.len();
    (visible, cursor, Arc::new(images), markers, Arc::default())
}

impl App {
    pub(super) fn take_pending_image_payloads(&mut self) -> Vec<(String, String)> {
        self.ensure_input_image_markers();
        self.input_image_markers = Default::default();
        std::mem::take(&mut self.pending_images)
    }

    pub(super) fn input_draft_snapshot(&self) -> InputUndoSnapshot {
        let images = self
            .input_undo_stack
            .last()
            .filter(|snapshot| snapshot.2.as_ref() == &self.pending_images)
            .map(|snapshot| Arc::clone(&snapshot.2))
            .unwrap_or_else(|| Arc::new(self.pending_images.clone()));
        let pasted_contents = self
            .input_undo_stack
            .last()
            .filter(|snapshot| snapshot.4.as_ref() == &self.pasted_contents)
            .map(|snapshot| Arc::clone(&snapshot.4))
            .unwrap_or_else(|| Arc::new(self.pasted_contents.clone()));
        (
            self.input.clone(),
            self.cursor_pos.min(self.input.len()),
            images,
            self.input_image_markers.clone(),
            pasted_contents,
        )
    }

    pub(super) fn take_input_draft(&mut self) -> InputUndoSnapshot {
        self.ensure_input_image_markers();
        (
            std::mem::take(&mut self.input),
            std::mem::replace(&mut self.cursor_pos, 0),
            Arc::new(std::mem::take(&mut self.pending_images)),
            std::mem::take(&mut self.input_image_markers),
            Arc::new(std::mem::take(&mut self.pasted_contents)),
        )
    }

    pub(super) fn restore_input_draft(&mut self, draft: InputUndoSnapshot) {
        self.terminal_reply_filter.reset();
        let (text, cursor, images, markers, pasted_contents) = draft;
        self.input = text;
        self.cursor_pos = super::input::floor_char_boundary(&self.input, cursor);
        self.pending_images = Arc::unwrap_or_clone(images);
        self.input_image_markers = markers;
        self.pasted_contents = Arc::unwrap_or_clone(pasted_contents);
        self.ensure_input_image_markers();
    }

    /// Missing/legacy metadata cannot distinguish a user literal from a marker.
    /// Preserve all existing text as literal and append fresh, owned markers.
    pub(super) fn ensure_input_image_markers(&mut self) {
        let mut seen = vec![false; self.pending_images.len()];
        let mut previous_end = 0;
        let valid = self
            .input_image_markers
            .spans
            .iter()
            .all(|&(start, end, n)| {
                let valid = n > 0
                    && n <= seen.len()
                    && !seen[n - 1]
                    && start >= previous_end
                    && start < end
                    && owned_marker_matches(self.input.get(start..end), &self.pending_images, n);
                if valid {
                    seen[n - 1] = true;
                    previous_end = end;
                }
                valid
            });
        if self.input_image_markers.text != self.input || !valid {
            self.input_image_markers.spans.clear();
        }
        let mut visible = vec![false; self.pending_images.len()];
        for &(_, _, n) in &self.input_image_markers.spans {
            visible[n - 1] = true;
        }
        for (index, present) in visible.into_iter().enumerate() {
            if !present {
                let start = self.input.len();
                // The fresh span owns its separator too, so transport text
                // remains exact without changing visual or command boundaries.
                if self
                    .input
                    .chars()
                    .last()
                    .is_some_and(|c| !c.is_whitespace())
                {
                    self.input.push(' ');
                }
                let marker = media::marker(&self.pending_images[index].0, index + 1);
                self.input.push_str(&marker);
                self.input_image_markers
                    .spans
                    .push((start, self.input.len(), index + 1));
            }
        }
        self.input_image_markers.text.clone_from(&self.input);
    }

    /// Rebase only spans that were owned before this exact insertion. An edit
    /// inside a marker damages that attachment, not an identical user literal.
    pub(super) fn input_images_inserted(
        &mut self,
        at: usize,
        len: usize,
        new_image: Option<usize>,
    ) {
        self.input_image_markers
            .spans
            .retain_mut(|(start, end, _)| {
                if at > *start && at < *end {
                    return false;
                }
                if at <= *start {
                    *start += len;
                    *end += len;
                }
                true
            });
        if let Some(number) = new_image {
            self.input_image_markers.spans.push((at, at + len, number));
        }
        self.reconcile_input_images();
    }

    pub(super) fn remove_input_range(&mut self, mut start: usize, mut end: usize) -> String {
        if start == end {
            return String::new();
        }
        self.ensure_input_image_markers();
        for &(at, marker_end, _) in &self.input_image_markers.spans {
            if at < end && marker_end > start {
                start = start.min(at);
                end = end.max(marker_end);
            }
        }
        let spans = paste_placeholder_spans(&self.pasted_contents, &self.input);
        let mut retained = vec![false; self.pasted_contents.len()];
        for &(at, label_end, index) in &spans {
            retained[index] = at >= end || label_end <= start;
        }
        let surviving: Vec<_> = spans
            .into_iter()
            .filter(|&(_, _, index)| retained[index])
            .collect();
        if !surviving.is_empty() {
            let mut proposed = self.input.clone();
            proposed.replace_range(start..end, "");
            let shifted = |at| if at >= end { at - (end - start) } else { at };
            let collision = surviving.iter().any(|&(at, label_end, _)| {
                proposed[shifted(at)..]
                    .match_indices(&self.input[at..label_end])
                    .any(|(offset, _)| {
                        !surviving
                            .iter()
                            .any(|&(owner, _, _)| shifted(owner) == shifted(at) + offset)
                    })
            });
            if collision {
                for &(at, label_end, index) in &surviving {
                    if end >= label_end {
                        end = end - (label_end - at) + self.pasted_contents[index].len();
                    }
                }
                expand_paste_spans(self, &surviving, start);
                start = self.cursor_pos;
            }
        }
        let mut index = 0;
        self.pasted_contents.retain(|_| {
            let keep = retained[index];
            index += 1;
            keep
        });
        self.input_image_markers
            .spans
            .retain_mut(|(at, marker_end, _)| {
                if *at < end && *marker_end > start {
                    return false;
                }
                if *at >= end {
                    *at -= end - start;
                    *marker_end -= end - start;
                }
                true
            });
        let removed = self.input.drain(start..end).collect();
        self.cursor_pos = start;
        self.reconcile_input_images();
        removed
    }

    /// Retain payloads only for intact, explicitly owned spans and rewrite only
    /// those spans when numbering changes. Literal lookalikes remain untouched.
    pub(super) fn reconcile_input_images(&mut self) {
        let mut spans = std::mem::take(&mut self.input_image_markers.spans);
        spans.retain(|&(start, end, n)| {
            n > 0
                && n <= self.pending_images.len()
                && owned_marker_matches(self.input.get(start..end), &self.pending_images, n)
        });
        spans.sort_unstable_by_key(|span| span.0);
        let mut keep = vec![false; self.pending_images.len()];
        for &(_, _, n) in &spans {
            keep[n - 1] = true;
        }
        let mut next = 0;
        let numbering: Vec<usize> = keep
            .iter()
            .map(|&keep| {
                if keep {
                    next += 1;
                    next
                } else {
                    0
                }
            })
            .collect();
        for index in (0..spans.len()).rev() {
            let (start, end, n) = spans[index];
            let separator = if self.input[start..end].starts_with(' ') {
                " "
            } else {
                ""
            };
            let marker = media::marker(&self.pending_images[n - 1].0, numbering[n - 1]);
            let replacement = format!("{separator}{marker}");
            if self.cursor_pos >= end {
                self.cursor_pos = self.cursor_pos - (end - start) + replacement.len();
            } else if self.cursor_pos > start {
                self.cursor_pos = start + replacement.len();
            }
            self.input.replace_range(start..end, &replacement);
            for later in spans.iter_mut().skip(index + 1) {
                later.0 = later.0 - (end - start) + replacement.len();
                later.1 = later.1 - (end - start) + replacement.len();
            }
            spans[index] = (start, start + replacement.len(), numbering[n - 1]);
        }
        let removed = media::summary(
            self.pending_images
                .iter()
                .zip(&keep)
                .filter(|(_, retained)| !**retained)
                .map(|((media_type, _), _)| media_type.as_str()),
            0,
        );
        let mut index = 0;
        self.pending_images.retain(|_| {
            let retain = keep[index];
            index += 1;
            retain
        });
        if !removed.is_empty() {
            self.set_status_notice(format!(
                "Detached {removed} · {} attached",
                self.pending_images.len()
            ));
        }
        self.input_image_markers.spans = spans;
        self.input_image_markers.text.clone_from(&self.input);
    }

    /// Transport text does not carry owned markers. On content-only restores,
    /// fresh owned spans can therefore be added without claiming any literal.
    pub(super) fn input_without_owned_image_markers(&self) -> String {
        let mut text = self.input.clone();
        if self.input_image_markers.text == text {
            for &(start, end, _) in self.input_image_markers.spans.iter().rev() {
                if text.get(start..end).is_some() {
                    text.replace_range(start..end, "");
                }
            }
        }
        text
    }
}

pub(in crate::tui::app) fn paste_placeholder_spans(
    pasted_contents: &[String],
    input: &str,
) -> Vec<(usize, usize, usize)> {
    let mut search_ends = std::collections::HashMap::new();
    let mut spans: Vec<_> = pasted_contents
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(index, content)| {
            let label = paste_placeholder(content);
            let search_end = search_ends.entry(label.clone()).or_insert(input.len());
            let start = input[..*search_end].rfind(&label)?;
            *search_end = start;
            Some((start, start + label.len(), index))
        })
        .collect();
    spans.sort_unstable_by_key(|&(start, _, _)| std::cmp::Reverse(start));
    spans
}

pub(in crate::tui::app) fn expand_paste_spans(
    app: &mut App,
    spans: &[(usize, usize, usize)],
    mut cursor: usize,
) {
    let contents = std::mem::take(&mut app.pasted_contents);
    for &(start, end, index) in spans {
        let content = &contents[index];
        app.remove_input_range(start, end);
        app.input.insert_str(start, content);
        app.input_images_inserted(start, content.len(), None);
        if cursor >= end {
            cursor = cursor - (end - start) + content.len();
        } else if cursor > start {
            cursor = start + content.len();
        }
    }
    app.cursor_pos = cursor;
}

pub(super) fn paste_placeholder(content: &str) -> String {
    let line_count = content.lines().count().max(1);
    format!(
        "[pasted {} line{}]",
        line_count,
        if line_count == 1 { "" } else { "s" }
    )
}
