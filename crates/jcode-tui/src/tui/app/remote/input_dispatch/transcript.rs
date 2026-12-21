// Purpose: Apply insert, append, replace and send events in local and remote composers.
// Invariants: Stash and restore typed text, image markers and undo state around standalone voice submissions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// └── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
use super::*;

fn set_transcript_input(app: &mut App, text: String) {
    app.clear_input_selection();
    app.input_typing_undo = None;
    app.input = text;
    app.cursor_pos = app.input.len();
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
}

fn transcript_send_text(text: &str) -> String {
    const TRANSCRIPTION_PREFIX: &str = "[transcription]";

    let trimmed_start = text.trim_start();
    if trimmed_start.is_empty()
        || trimmed_start.starts_with(TRANSCRIPTION_PREFIX)
        || trimmed_start.starts_with('/')
        || trimmed_start.starts_with('!')
    {
        return text.to_string();
    }

    format!("{} {}", TRANSCRIPTION_PREFIX, trimmed_start)
}

fn queue_transcript_input(app: &mut App) {
    input::queue_message(app);
    let count = app.queued_messages.len();
    app.set_status_notice(format!(
        "Transcript queued ({} message{})",
        count,
        if count == 1 { "" } else { "s" }
    ));
}

fn submit_transcript_input(app: &mut App) {
    if app.intercept_login_or_chat_key() {
        return;
    }
    // An armed new-session prompt takes precedence over steering or queueing.
    if input::route_prompt_to_new_session_local(app) {
        return;
    }
    match app.send_action(false) {
        SendAction::Submit => app.submit_input(),
        SendAction::Queue => queue_transcript_input(app),
        SendAction::Interleave => {
            let prepared = input::take_prepared_input(app);
            input::stage_local_interleave(app, prepared.expanded, prepared.images);
        }
    }
}

async fn submit_remote_transcript_input(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> Result<()> {
    if app.intercept_login_or_chat_key() {
        return Ok(());
    }
    input::promote_dropped_images(app);
    if let Some(reason) = remote.video_send_error(&app.pending_images) {
        app.push_display_message(DisplayMessage::error(reason));
        return Ok(());
    }
    let trimmed = app.input.trim().to_string();
    if trimmed.is_empty() {
        app.set_status_notice("Transcript was empty");
        return Ok(());
    }

    if trimmed.starts_with('/') {
        let prepared = input::take_prepared_input(app);
        submit_remote_slash_input(app, remote, prepared).await?;
        return Ok(());
    }

    if let Some(command) = input::extract_input_shell_command(&trimmed) {
        let raw_input = std::mem::take(&mut app.input);
        app.cursor_pos = 0;
        app.clear_input_undo_history();
        submit_remote_input_shell(app, remote, raw_input, command.to_string()).await?;
        return Ok(());
    }

    if app.route_next_prompt_to_new_session && app.pending_login.is_none() {
        let prepared = input::take_prepared_input(app);
        return route_prepared_input_to_new_remote_session(app, remote, prepared).await;
    }

    match app.send_action(false) {
        SendAction::Submit => {
            let prepared = input::take_prepared_input(app);
            app.automatic_failover_targets.clear();
            app.automatic_failover_stopped = false;
            app.push_display_message(DisplayMessage {
                role: "user".to_string(),
                content: prepared.raw_input,
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
            app.begin_remote_send(remote, prepared.expanded, prepared.images, false)
                .await?;
        }
        SendAction::Queue => queue_transcript_input(app),
        SendAction::Interleave => {
            let prepared = input::take_prepared_input(app);
            app.send_interleave_now(prepared.expanded, prepared.images, remote)
                .await;
        }
    }

    Ok(())
}

pub(in crate::tui::app) fn apply_transcript_event(
    app: &mut App,
    text: String,
    mode: TranscriptMode,
) {
    if text.trim().is_empty() {
        app.set_status_notice("Transcript was empty");
        return;
    }

    app.cancel_prompt_history_search();
    match mode {
        TranscriptMode::Insert => {
            input::insert_input_text(app, &text);
            app.set_status_notice("Transcript inserted");
        }
        TranscriptMode::Append => {
            let mut combined = app.input.clone();
            combined.push_str(&text);
            set_transcript_input(app, combined);
            app.set_status_notice("Transcript appended");
        }
        TranscriptMode::Replace => {
            set_transcript_input(app, text);
            app.set_status_notice("Transcript replaced input");
        }
        TranscriptMode::Send => {
            let text = transcript_send_text(&text);
            input::insert_input_text(app, &text);
            submit_transcript_input(app);
        }
    }

    app.follow_chat_bottom_for_typing();
}

/// Composer state set aside while a voice transcript is sent as its own
/// prompt, so text the user already typed is neither sent nor lost.
struct StashedDraft {
    input: String,
    cursor_pos: usize,
    pasted_contents: Vec<String>,
    pending_images: Vec<(String, String)>,
    image_markers: crate::tui::app::input_images::InputImageMarkers,
    undo: Vec<crate::tui::app::input_images::InputUndoSnapshot>,
    undo_image_counts: Vec<usize>,
    cleared_draft_images: Vec<(usize, Vec<(String, String)>)>,
}

fn stash_draft_for_voice(app: &mut App, transcript: &str) -> StashedDraft {
    let stash = StashedDraft {
        input: std::mem::take(&mut app.input),
        cursor_pos: std::mem::take(&mut app.cursor_pos),
        pasted_contents: std::mem::take(&mut app.pasted_contents),
        pending_images: std::mem::take(&mut app.pending_images),
        image_markers: std::mem::take(&mut app.input_image_markers),
        undo: std::mem::take(&mut app.input_undo_stack),
        undo_image_counts: std::mem::take(&mut app.input_undo_image_counts),
        cleared_draft_images: std::mem::take(&mut app.cleared_draft_images),
    };
    app.input = jcode_session_types::wrap_transcription(transcript);
    app.cursor_pos = app.input.len();
    stash
}

fn restore_draft_after_voice(app: &mut App, stash: StashedDraft) {
    // Submission consumes the composer. Anything left means it was kept (for
    // example an oversized prompt), which must not be silently replaced.
    if !app.input.is_empty() {
        return;
    }
    app.input = stash.input;
    app.cursor_pos = stash.cursor_pos.min(app.input.len());
    app.pasted_contents = stash.pasted_contents;
    app.pending_images = stash.pending_images;
    app.input_image_markers = stash.image_markers;
    app.ensure_input_image_markers();
    app.input_undo_stack = stash.undo;
    app.input_undo_image_counts = stash.undo_image_counts;
    app.cleared_draft_images = stash.cleared_draft_images;
    app.reset_tab_completion();
    app.sync_model_picker_preview_from_input();
}

/// Send a built-in voice transcript from a local (in-process) session. It is
/// wrapped in `<transcription>` tags, sent as soon as possible like Enter
/// (steering an active turn), and the typed draft is left untouched.
pub(in crate::tui::app) fn submit_voice_transcript(app: &mut App, transcript: &str) {
    let stash = stash_draft_for_voice(app, transcript);
    submit_transcript_input(app);
    restore_draft_after_voice(app, stash);
    app.follow_chat_bottom_for_typing();
}

/// Remote-session counterpart of [`submit_voice_transcript`].
pub(in crate::tui::app) async fn submit_remote_voice_transcript(
    app: &mut App,
    remote: &mut RemoteConnection,
    transcript: &str,
) -> Result<()> {
    let stash = stash_draft_for_voice(app, transcript);
    let result = submit_remote_transcript_input(app, remote).await;
    restore_draft_after_voice(app, stash);
    app.follow_chat_bottom_for_typing();
    result
}

pub(in crate::tui::app) async fn apply_remote_transcript_event(
    app: &mut App,
    remote: &mut RemoteConnection,
    text: String,
    mode: TranscriptMode,
) -> Result<()> {
    if text.trim().is_empty() {
        app.set_status_notice("Transcript was empty");
        return Ok(());
    }

    app.cancel_prompt_history_search();
    match mode {
        TranscriptMode::Send => {
            let text = transcript_send_text(&text);
            input::insert_input_text(app, &text);
            submit_remote_transcript_input(app, remote).await?;
        }
        _ => apply_transcript_event(app, text, mode),
    }

    app.follow_chat_bottom_for_typing();
    Ok(())
}
