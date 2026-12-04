use super::*;

pub(in crate::tui::app) fn handle_paste(app: &mut App, text: String) {
    app.rewind_ui.last_empty_escape = None;
    // An open question dialog owns the keyboard, and so its paste.
    if let Some(dialog) = app.dialog.as_mut().filter(|dialog| dialog.is_ask_user()) {
        dialog.paste_ask_user(&text);
        return;
    }
    if app
        .dialog
        .as_mut()
        .is_some_and(|dialog| dialog.paste_plugin_source(&text))
    {
        return;
    }
    if app.paste_account_manager_prompt(&text) {
        return;
    }
    if app.append_ssh_login_input(&text) {
        return;
    }
    paste_guard::note_paste();
    if crate::tui::is_ssh_remote() {
        // Paths belong to the remote machine, not the client's filesystem.
        handle_text_paste(app, text);
        app.set_status_notice("SSH paste: text only. File paths refer to the remote host; paste image bytes from the clipboard to attach an image.");
        return;
    }
    // Bracketed paste delivers text. Clipboard images use explicit shortcuts.
    if let Some(paths) = parse_dropped_paths(&text) {
        let item_count = paths.len();
        let mut image_count = 0;
        let mut file_count = 0;
        for (index, path) in paths.into_iter().enumerate() {
            if index > 0 {
                insert_input_text(app, " ");
            }
            if let Some((media_type, data)) = load_dropped_image(&path) {
                attach_image(
                    app,
                    media_type,
                    base64::engine::general_purpose::STANDARD.encode(data),
                );
                image_count += 1;
            } else {
                insert_input_text(app, &format_dropped_path(&path, item_count > 1));
                file_count += 1;
            }
        }
        let notice = match (image_count, file_count) {
            (images, 0) => format!(
                "Dropped {images} image{}",
                if images == 1 { "" } else { "s" }
            ),
            (0, files) => format!("Dropped {files} file{}", if files == 1 { "" } else { "s" }),
            (images, files) => format!(
                "Dropped {images} image{} and {files} file{}",
                if images == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" }
            ),
        };
        app.set_status_notice(notice);
    } else if let Some(url) = super::super::extract_image_url(&text) {
        crate::logging::info(&format!("Downloading image from pasted URL: {}", url));
        app.set_status_notice("Downloading image...");
        let session_id = active_clipboard_session_id(app);
        spawn_blocking_or_thread(move || {
            let content = download_image_url_content(&url).unwrap_or_else(|| {
                ClipboardPasteContent::Error("Failed to download image".to_string())
            });
            publish_clipboard_result(
                session_id,
                ClipboardPasteKind::ImageUrl {
                    fallback_text: Some(text),
                },
                content,
            );
        });
    } else {
        handle_text_paste(app, text);
    }
}

pub(in crate::tui::app) fn handle_text_paste(app: &mut App, text: String) {
    crate::logging::info(&format!(
        "Text paste: {} chars, {} lines",
        text.len(),
        text.lines().count()
    ));

    let line_count = text.lines().count().max(1);
    if line_count < 5 {
        insert_input_text(app, &text);
        return;
    }
    if app.input_selection().is_none() && expand_matching_paste(app, &text) {
        return;
    }

    let placeholder = paste_placeholder(&text);
    insert_input_text_with_undo(app, &placeholder, false, Some(text));
}

fn expand_matching_paste(app: &mut App, text: &str) -> bool {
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
