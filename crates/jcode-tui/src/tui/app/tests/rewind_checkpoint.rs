// Purpose: Exercise selector filtering, double Escape handling and remote checkpoint responses.
// Invariants: Correlate replies with the active request and replace history before refilling the prompt.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// └── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
use super::*;

#[test]
fn test_rewind_selector_lists_user_checkpoints_not_initial_hidden_context() {
    let mut app = create_test_app();

    for idx in 1..=2 {
        let prompt = format!("msg-{}", idx);
        let checkpoint = app.session.create_rewind_checkpoint(&prompt).unwrap();
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: prompt,
                cache_control: None,
            }],
        );
        app.bind_local_rewind_checkpoint(Some(checkpoint.id));
    }

    app.input = "/rewind".to_string();
    app.submit_input();

    let dialog = app.dialog.as_ref().expect("checkpoint dialog");
    assert!(dialog.is_rewind());
    let rows = dialog.item_summaries();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].starts_with("msg-1"));
    assert!(rows[1].starts_with("msg-2"));
    assert_eq!(rows[2], "(current)");
    assert!(!rows.iter().any(|row| row.contains("Session Context")));
}

#[test]
fn test_rewind_autocomplete_does_not_fuzzy_rewrite_numeric_targets() {
    let mut app = create_test_app();
    app.session.replace_messages(Vec::new());

    for idx in 1..=3 {
        app.session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("msg-{}", idx),
                cache_control: None,
            }],
        );
    }

    app.input = "/rewind 10".to_string();
    assert!(!app.autocomplete());
    assert_eq!(app.input, "/rewind 10");

    app.input = "/rewind 2".to_string();
    assert!(!app.autocomplete());
    assert_eq!(app.input, "/rewind 2");
}
use crate::protocol::{RewindCheckpoint, RewindMode, RewindResult, RewindTargetKind, ServerEvent};
use crate::tui::dialog::Dialog;

pub(super) fn rewind_result(mode: RewindMode) -> RewindResult {
    RewindResult {
        target_kind: RewindTargetKind::UserPrompt,
        mode,
        prompt: "original 日本語\nsecond line".to_string(),
        images: Vec::new(),
        removed_messages: 3,
        restored_files: 1,
        skipped_files: Vec::new(),
    }
}

fn rewind_checkpoint() -> RewindCheckpoint {
    RewindCheckpoint {
        target_kind: RewindTargetKind::UserPrompt,
        id: "checkpoint-stable".to_string(),
        message_index: 0,
        prompt: "original 日本語\nsecond line".to_string(),
        timestamp: None,
        can_restore_files: true,
        changed_file_count: 1,
    }
}

#[test]
fn checkpoint_rewind_double_escape_is_idle_empty_only_and_resets_on_other_keys() {
    let mut app = create_test_app();
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.last_empty_escape.is_some());
    app.handle_key(KeyCode::Left, KeyModifiers::empty())
        .unwrap();
    assert!(app.rewind_ui.last_empty_escape.is_none());
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.is_rewind()));
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.last_empty_escape.is_none());

    app.input = "keep my draft".to_string();
    app.cursor_pos = app.input.len();
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.input.is_empty());
    assert!(
        app.rewind_ui.last_empty_escape.is_none(),
        "draft clearing cannot arm rewind"
    );
    app.undo_input_change();
    assert_eq!(app.input, "keep my draft");
    app.input.clear();
    app.pending_images
        .push(("image/png".to_string(), "data".to_string()));
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(
        app.rewind_ui.last_empty_escape.is_none(),
        "image-only draft cannot arm rewind"
    );
    app.is_processing = true;
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.cancel_requested);
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.last_empty_escape.is_none());
}

#[test]
fn checkpoint_rewind_escape_timeout_repeat_paste_and_modal_are_not_second_escape() {
    let mut app = create_test_app();
    app.rewind_ui.last_empty_escape = Some(Instant::now() - Duration::from_secs(2));
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.dialog.is_none());
    let repeat = crossterm::event::KeyEvent::new_with_kind(
        KeyCode::Esc,
        KeyModifiers::empty(),
        crossterm::event::KeyEventKind::Repeat,
    );
    app.handle_key_press_event(repeat).unwrap();
    assert!(app.dialog.is_none());
    app.handle_paste("pasted".to_string());
    assert!(app.rewind_ui.last_empty_escape.is_none());
    app.input.clear();
    app.rewind_ui.last_empty_escape = Some(Instant::now());
    app.dialog = Some(Dialog::rewind_loading());
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.last_empty_escape.is_none());
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(
        app.dialog.is_none(),
        "Esc closing an overlay cannot arm rewind"
    );
}

#[test]
fn checkpoint_rewind_completion_restores_exact_prompt_without_submission_and_files_preserve_draft()
{
    let mut app = create_test_app();
    app.input = "existing draft".to_string();
    app.cursor_pos = app.input.len();
    app.dialog = Some(Dialog::rewind_loading());
    app.finish_checkpoint_rewind(rewind_result(RewindMode::FilesOnly));
    assert_eq!(app.input, "existing draft");
    assert!(app.dialog.is_none());
    app.rate_limit_reset = Some(Instant::now());
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "removed pending prompt".to_string(),
        images: Vec::new(),
        is_system: false,
        system_reminder: None,
        auto_retry: true,
        retry_attempts: 0,
        retry_at: Some(Instant::now()),
        overload_attempts: 0,
    });
    app.pending_turn = true;
    app.pending_queued_dispatch = true;
    app.last_submitted_input = Some("old prompt".to_string());
    app.finish_checkpoint_rewind(rewind_result(RewindMode::ConversationOnly));
    assert_eq!(app.input, "original 日本語\nsecond line");
    assert_eq!(app.cursor_pos, app.input.len());
    assert!(!app.pending_turn);
    assert!(!app.pending_queued_dispatch);
    assert!(app.rate_limit_reset.is_none());
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.last_submitted_input.is_none());
    assert!(!app.submit_input_on_startup);
    app.undo_input_change();
    assert_eq!(app.input, "existing draft");
}

#[test]
fn checkpoint_rewind_remote_command_requests_list_and_correlates_reply() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = super::rewind_checkpoint::checkpoint_remote();
    remote.mark_history_loaded();
    app.remote_session_id = Some("session-rewind".to_string());
    app.is_remote = true;
    app.input = "/rewind".to_string();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    let id = app.rewind_ui.list_request.as_ref().unwrap().0;
    assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.is_rewind()));
    app.handle_server_event(
        ServerEvent::RewindCheckpoints {
            id: id + 1,
            session_id: "session-rewind".to_string(),
            checkpoints: vec![rewind_checkpoint()],
        },
        &mut remote,
    );
    assert!(app.dialog.as_ref().unwrap().item_summaries().is_empty());
    app.handle_server_event(
        ServerEvent::RewindCheckpoints {
            id,
            session_id: "session-rewind".to_string(),
            checkpoints: vec![rewind_checkpoint()],
        },
        &mut remote,
    );
    assert_eq!(
        app.dialog.as_ref().unwrap().item_summaries(),
        vec!["original 日本語 · You", "(current)"]
    );
    rt.block_on(app.handle_remote_key(KeyCode::Up, KeyModifiers::empty(), &mut remote))
        .unwrap();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    rt.block_on(app.handle_remote_key(KeyCode::Char('2'), KeyModifiers::empty(), &mut remote))
        .unwrap();
    let restore_id = app.rewind_ui.restore_request.as_ref().unwrap().0;
    assert!(!remote.has_loaded_history());
    app.handle_server_event(
        ServerEvent::Error {
            id: restore_id,
            message: "file conflict".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(
        remote.has_loaded_history(),
        "failed restore cannot suppress later prompts"
    );
    assert!(app.dialog.is_some());
    assert!(!app.dialog.as_ref().unwrap().pending_rewind);
    assert!(app.rewind_ui.restore_request.is_none());
}

#[test]
fn checkpoint_rewind_remote_stale_completion_cannot_replace_draft() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = super::rewind_checkpoint::checkpoint_remote();
    app.remote_session_id = Some("new-session".to_string());
    app.rewind_ui.restore_request =
        Some((17, "old-session".to_string(), RewindMode::ConversationOnly));
    app.input = "new session draft".to_string();
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id: 17,
            session_id: "old-session".to_string(),
            result: rewind_result(RewindMode::ConversationOnly),
        },
        &mut remote,
    );
    assert_eq!(app.input, "new session draft");
    app.remote_session_id = Some("old-session".to_string());
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id: 18,
            session_id: "old-session".to_string(),
            result: rewind_result(RewindMode::ConversationOnly),
        },
        &mut remote,
    );
    assert_eq!(app.input, "new session draft");
    app.handle_server_event(
        super::rewind_recovery::empty_history(17, "old-session"),
        &mut remote,
    );
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id: 17,
            session_id: "old-session".to_string(),
            result: rewind_result(RewindMode::ConversationOnly),
        },
        &mut remote,
    );
    assert_eq!(app.input, "original 日本語\nsecond line");
    assert!(app.rewind_ui.restore_request.is_none());
}

#[test]
fn checkpoint_rewind_remote_double_escape_opens_same_selector() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = super::rewind_checkpoint::checkpoint_remote();
    app.remote_session_id = Some("session-rewind".to_string());
    rt.block_on(app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert!(app.dialog.is_none());
    rt.block_on(app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.is_rewind()));
    assert!(app.rewind_ui.list_request.is_some());
}

#[path = "rewind_checkpoint/checkpoint_composer.rs"]
mod checkpoint_composer;

#[test]
fn checkpoint_rewind_session_switch_invalidates_pending_response() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = super::rewind_checkpoint::checkpoint_remote();
    app.remote_session_id = Some("old-session".to_string());
    app.rewind_ui.restore_request =
        Some((17, "old-session".to_string(), RewindMode::ConversationOnly));
    app.dialog = Some(Dialog::rewind_loading());
    app.handle_server_event(
        ServerEvent::SessionId {
            session_id: "new-session".to_string(),
        },
        &mut remote,
    );
    assert!(app.rewind_ui.restore_request.is_none());
    assert!(app.dialog.is_none());
    app.input = "new session draft".to_string();
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id: 17,
            session_id: "old-session".to_string(),
            result: rewind_result(RewindMode::ConversationOnly),
        },
        &mut remote,
    );
    assert_eq!(app.input, "new session draft");
}

#[test]
fn checkpoint_rewind_remote_empty_history_replaces_transcript_before_prompt_refill() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = super::rewind_checkpoint::checkpoint_remote();
    remote.mark_history_loaded();
    app.remote_session_id = Some("session-first-rewind".to_string());
    app.push_display_message(DisplayMessage::user("removed first prompt"));
    app.push_display_message(DisplayMessage::assistant("removed assistant"));
    app.append_streaming_text("stale assistant tail");
    let id = rt
        .block_on(remote.rewind_checkpoint("first".to_string(), RewindMode::ConversationOnly))
        .unwrap();
    app.rewind_ui.restore_request = Some((
        id,
        "session-first-rewind".to_string(),
        RewindMode::ConversationOnly,
    ));
    app.dialog = Some(Dialog::rewind_loading());
    app.handle_server_event(
        ServerEvent::History {
            messages_base_count: None,
            images_unchanged: false,
            available_service_tiers: None,
            provider_oauth_account_label: None,
            id,
            session_id: "session-first-rewind".to_string(),
            messages: Vec::new(),
            images: Vec::new(),
            provider_name: None,
            provider_model: None,
            subagent_model: None,
            gateway_route: None,
            agent_model_overrides: Default::default(),
            autoreview_enabled: None,
            autojudge_enabled: None,
            available_models: Vec::new(),
            available_model_routes: Vec::new(),
            mcp_servers: Vec::new(),
            skills: Vec::new(),
            total_tokens: None,
            token_usage_totals: None,
            all_sessions: Vec::new(),
            client_count: None,
            is_canary: None,
            reload_recovery: None,
            server_version: None,
            server_name: None,
            server_icon: None,
            server_has_update: None,
            was_interrupted: None,
            connection_type: None,
            status_detail: None,
            upstream_provider: None,
            provider_oauth_email: None,
            resolved_credential: None,
            reasoning_effort: None,
            service_tier: None,
            account_labels: Vec::new(),
            compaction_mode: crate::config::CompactionMode::Reactive,
            activity: None,
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            applets: Default::default(),
        },
        &mut remote,
    );
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.content.contains("removed"))
    );
    assert!(app.streaming_text().is_empty());
    assert!(
        app.input.is_empty(),
        "History cannot refill the prompt before restore completion"
    );
    assert!(app.dialog.is_some());
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id,
            session_id: "session-first-rewind".to_string(),
            result: rewind_result(RewindMode::ConversationOnly),
        },
        &mut remote,
    );
    assert_eq!(app.input, "original 日本語\nsecond line");
    assert!(app.dialog.is_none());
    assert!(!app.pending_turn);
}

#[path = "rewind_checkpoint/assistant_checkpoints.rs"]
mod assistant_checkpoints;

pub(super) fn checkpoint_remote() -> crate::tui::backend::RemoteConnection {
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.note_server_capabilities(&["rewind_checkpoints".into()]);
    remote
}
