// Purpose: Submit voice and external transcripts during history search with image and multiline paste drafts.
// Invariants: Restore the original payload before dictation and preserve search state for empty or separately sent speech.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

async fn history_transcript_read_request(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
) -> serde_json::Value {
    use tokio::io::AsyncBufReadExt;
    loop {
        let mut line = String::new();
        let bytes = tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(bytes, 0, "remote request stream closed");
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        if matches!(request["type"].as_str(), Some("message" | "input_shell")) {
            return request;
        }
    }
}

fn history_transcript_attach_image(app: &mut App) {
    super::super::input_images::attach_image(app, "image/png".into(), "fixture-image".into());
}

const HISTORY_TRANSCRIPT_PASTE: &str = "一\n🦀\nkolme\n四\nfem\nستة";

fn history_transcript_draft(query: Option<&str>) -> App {
    let mut app = create_test_app();
    app.persisted_prompt_history = Some(vec!["saved history prompt".into()]);
    super::super::input::insert_input_text(&mut app, "draft 🦀 ");
    history_transcript_attach_image(&mut app);
    super::super::input::insert_input_text(&mut app, " ");
    super::super::input::handle_text_paste(&mut app, HISTORY_TRANSCRIPT_PASTE.into());
    assert_eq!(app.pasted_contents, vec![HISTORY_TRANSCRIPT_PASTE]);
    assert!(!app.input.contains(HISTORY_TRANSCRIPT_PASTE));
    app.cursor_pos = "draft 🦀 ".len();
    if let Some(query) = query {
        app.handle_key(KeyCode::Char('r'), KeyModifiers::CONTROL)
            .unwrap();
        for ch in query.chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE)
                .unwrap();
        }
        assert!(app.pending_images.is_empty());
        assert!(app.pasted_contents.is_empty());
    }
    app.ensure_input_image_markers();
    app
}

#[test]
fn history_search_dictation_completion_sends_complete_local_draft() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for query in ["", "saved", "zzzz-no-match"] {
        for busy in [false, true] {
            let mut app = history_transcript_draft(Some(query));
            app.is_processing = busy;
            app.queue_mode = true;
            app.dictation_in_flight = true;
            app.dictation_request_id = Some("history-dictation".into());
            app.dictation_target_session_id = Some(app.session.id.clone());
            let event = crate::bus::BusEvent::DictationCompleted {
                dictation_id: "history-dictation".into(),
                session_id: Some(app.session.id.clone()),
                text: "dictated".into(),
                mode: crate::protocol::TranscriptMode::Send,
            };
            assert!(super::super::local::handle_bus_event(&mut app, Ok(event)));
            let expected = format!("draft 🦀 [transcription] dictated {HISTORY_TRANSCRIPT_PASTE}");
            if busy {
                assert_eq!(app.queued_messages, vec![expected]);
                assert_eq!(
                    app.queued_message_images,
                    vec![("image/png".into(), "fixture-image".into())]
                );
            } else {
                let blocks = &app.session.messages.last().unwrap().content;
                let text: String = blocks
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(text, expected);
                assert!(blocks.iter().any(|block| matches!(block,
                    ContentBlock::Image { media_type, data }
                    if media_type == "image/png" && data == "fixture-image"
                )));
                assert!(app.pending_turn);
            }
            assert!(app.prompt_history_search.is_none());
            assert!(!app.dictation_in_flight);
        }
    }
}

#[test]
fn history_search_transcript_modes_restore_original_before_remote_event() {
    use crate::protocol::TranscriptMode;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for query in ["", "saved", "zzzz-no-match"] {
        for mode in [
            TranscriptMode::Send,
            TranscriptMode::Insert,
            TranscriptMode::Append,
            TranscriptMode::Replace,
        ] {
            let mut app = history_transcript_draft(Some(query));
            app.is_remote = true;
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            let peer = remote.take_dummy_peer().unwrap();
            let (reader, _writer) = peer.into_split();
            let mut reader = tokio::io::BufReader::new(reader);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 20)).unwrap();
            rt.block_on(super::super::remote::handle_remote_event(
                &mut app,
                &mut terminal,
                &mut remote,
                &mut super::super::remote::RemoteRunState::default(),
                crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::Transcript {
                    text: "dictated".into(),
                    mode,
                }),
            ))
            .unwrap();
            if mode == TranscriptMode::Send {
                let sent = rt.block_on(history_transcript_read_request(&mut reader));
                assert_eq!(sent["type"], "message");
                assert_eq!(
                    sent["content"],
                    format!("draft 🦀 [transcription] dictated {HISTORY_TRANSCRIPT_PASTE}")
                );
                assert_eq!(
                    sent["images"],
                    serde_json::json!([["image/png", "fixture-image"]])
                );
                assert!(!app.pending_turn);
                assert!(app.current_message_id.is_some());
            } else {
                let mut expected = history_transcript_draft(None);
                expected.handle_local_dictation_completed("dictated".into(), mode);
                assert_eq!(app.input_draft_snapshot(), expected.input_draft_snapshot());
                let prepared = super::super::input::take_prepared_input(&mut app);
                let expected = super::super::input::take_prepared_input(&mut expected);
                assert_eq!(prepared.expanded, expected.expanded);
                assert_eq!(
                    prepared.images,
                    vec![("image/png".into(), "fixture-image".into())]
                );
                assert_eq!(prepared.pasted_contents, expected.pasted_contents);
            }
            assert!(app.prompt_history_search.is_none());
        }
    }
}

#[test]
fn history_search_empty_transcript_keeps_search_and_complete_draft() {
    use crate::protocol::TranscriptMode;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for query in ["", "saved", "zzzz-no-match"] {
        for mode in [
            TranscriptMode::Insert,
            TranscriptMode::Append,
            TranscriptMode::Replace,
            TranscriptMode::Send,
        ] {
            for remote_mode in [false, true] {
                let mut app = history_transcript_draft(Some(query));
                let preview = app.input_draft_snapshot();
                let original = app
                    .prompt_history_search
                    .as_ref()
                    .unwrap()
                    .original_draft
                    .clone();
                if remote_mode {
                    let mut remote = crate::tui::backend::RemoteConnection::dummy();
                    rt.block_on(super::super::remote::apply_remote_transcript_event(
                        &mut app,
                        &mut remote,
                        " \n ".into(),
                        mode,
                    ))
                    .unwrap();
                } else {
                    app.handle_local_dictation_completed(" \n ".into(), mode);
                }
                assert_eq!(app.prompt_history_search.as_ref().unwrap().query, query);
                assert_eq!(app.input_draft_snapshot(), preview);
                app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
                assert_eq!(app.input_draft_snapshot(), original);
                assert!(!app.pending_turn);
                assert!(app.current_message_id.is_none());
            }
        }
    }
}

#[test]
fn history_search_separate_voice_send_preserves_search_and_original_payloads() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for query in ["", "saved", "zzzz-no-match"] {
        for remote_mode in [false, true] {
            let mut app = history_transcript_draft(Some(query));
            let preview = app.input_draft_snapshot();
            let original = app
                .prompt_history_search
                .as_ref()
                .unwrap()
                .original_draft
                .clone();
            if remote_mode {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                let peer = remote.take_dummy_peer().unwrap();
                let (reader, _writer) = peer.into_split();
                let mut reader = tokio::io::BufReader::new(reader);
                rt.block_on(super::super::remote::submit_remote_voice_transcript(
                    &mut app,
                    &mut remote,
                    "voice only",
                ))
                .unwrap();
                let sent = rt.block_on(history_transcript_read_request(&mut reader));
                assert_eq!(
                    sent["content"],
                    "<transcription>\nvoice only\n</transcription>"
                );
                assert!(sent.get("images").is_none());
            } else {
                super::super::remote::submit_voice_transcript(&mut app, "voice only");
                let blocks = &app.session.messages.last().unwrap().content;
                assert!(
                    matches!(blocks.as_slice(), [ContentBlock::Text { text, .. }]
                    if text == "<transcription>\nvoice only\n</transcription>")
                );
            }
            assert_eq!(app.prompt_history_search.as_ref().unwrap().query, query);
            assert_eq!(app.input_draft_snapshot(), preview);
            app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
            assert_eq!(app.input_draft_snapshot(), original);
        }
    }
}
