// Purpose: Check custom titles, todo summaries, saved metadata probes and timestamp aggregation across appended messages.
// Invariants: Keep custom titles above generated suggestions and preserve saved state when older journals omit it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn load_sessions_prefers_custom_title_over_generated_title() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let mut session = Session::create_with_id(
        "session_customtitle_1770000000000".to_string(),
        None,
        Some("Generated first prompt".to_string()),
    );
    session.rename_title(Some("Custom release planning".to_string()));
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "please plan the release".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save session");
    invalidate_session_list_cache();

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|session| session.id == "session_customtitle_1770000000000")
        .expect("custom title session present");
    assert_eq!(loaded.title, "Custom release planning");
    assert!(loaded.search_index.contains("custom release planning"));
    assert!(!loaded.search_index.contains("generated first prompt"));
}

#[test]
fn load_sessions_prefers_todo_group_over_generated_title() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let session_id = "session_todotitle_1770000000000";

    let mut session = Session::create_with_id(
        session_id.to_string(),
        None,
        Some("Generated first prompt".to_string()),
    );
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "please improve the session picker".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save session");
    let sessions_dir = temp.path().join("sessions");
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    assert!(
        parse_jcode_session_info(&sessions_dir, session_id, &catchup)
            .expect("session without todos")
            .todo_statuses
            .is_empty()
    );
    crate::todo::save_todos(
        session_id,
        &[crate::todo::TodoItem {
            lane_after: None,
            lane_owner: None,
            content: "Wire todo title into picker".to_string(),
            status: "in_progress".to_string(),
            priority: "high".to_string(),
            id: "wire-title".to_string(),
            group: Some("Improve resume session names".to_string()),
            confidence: Some(crate::todo::ConfidenceState::Plausible),
            completion_confidence: None,
            waiting_reason: None,
            requires_user_auth: None,
            waiting_on: Vec::new(),
            confidence_history: vec![crate::todo::ConfidenceState::Plausible],
            blocked_by: Vec::new(),
            assigned_to: None,
            stage: None,
            details: None,
        }],
    )
    .expect("save todos");
    invalidate_session_list_cache();

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|session| session.id == session_id)
        .expect("todo-titled session present");
    assert_eq!(loaded.title, "Improve resume session names");
    assert_eq!(loaded.todo_statuses, ["in_progress"]);
    assert!(loaded.search_index.contains("improve resume session names"));

    let mut legacy = serde_json::to_value(loaded).expect("serialize picker session");
    legacy.as_object_mut().unwrap().remove("todo_statuses");
    let legacy: SessionInfo = serde_json::from_value(legacy).expect("legacy picker session");
    assert!(legacy.todo_statuses.is_empty());

    let mut todos = crate::todo::load_todos(session_id).expect("load todos");
    for (index, status) in ["pending", "completed", "cancelled", "future_status"]
        .into_iter()
        .enumerate()
    {
        let mut todo = todos[0].clone();
        todo.id = format!("status-{index}");
        todo.status = status.to_string();
        todos.push(todo);
    }
    crate::todo::save_todos(session_id, &todos).expect("save mixed statuses");
    let loaded = parse_jcode_session_info(&sessions_dir, session_id, &catchup)
        .expect("session with mixed todo statuses");
    assert_eq!(
        loaded.todo_statuses,
        ["in_progress", "pending", "completed", "future_status"]
    );
}

#[test]
fn load_sessions_keeps_custom_title_over_todo_group() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let session_id = "session_customtodotitle_1770000000000";

    let mut session = Session::create_with_id(
        session_id.to_string(),
        None,
        Some("Generated first prompt".to_string()),
    );
    session.rename_title(Some("Manual session title".to_string()));
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "please improve the session picker".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save session");
    crate::todo::save_todos(
        session_id,
        &[crate::todo::TodoItem {
            lane_after: None,
            lane_owner: None,
            content: "Wire todo title into picker".to_string(),
            status: "in_progress".to_string(),
            priority: "high".to_string(),
            id: "wire-title".to_string(),
            group: Some("Automatic todo title".to_string()),
            confidence: Some(crate::todo::ConfidenceState::Plausible),
            completion_confidence: None,
            waiting_reason: None,
            requires_user_auth: None,
            waiting_on: Vec::new(),
            confidence_history: vec![crate::todo::ConfidenceState::Plausible],
            blocked_by: Vec::new(),
            assigned_to: None,
            stage: None,
            details: None,
        }],
    )
    .expect("save todos");
    invalidate_session_list_cache();

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|session| session.id == session_id)
        .expect("custom todo-titled session present");
    assert_eq!(loaded.title, "Manual session title");
}

#[test]
fn load_sessions_caps_saved_sessions_within_global_scan_limit() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _scan_limit = EnvVarGuard::set_str("JCODE_SESSION_PICKER_MAX_SESSIONS", "50");

    let mut saved_session = Session::create_with_id(
        "session_saved_beyond_scan_limit".to_string(),
        Some("/tmp/saved-beyond-scan".to_string()),
        Some("Saved Beyond Scan".to_string()),
    );
    saved_session.mark_saved(Some("Pinned Session".to_string()));
    saved_session.append_stored_message(crate::session::StoredMessage {
        id: "saved-msg".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "keep this bookmarked session visible".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    saved_session.save().expect("save saved session");

    for idx in 0..55 {
        let mut session = Session::create_with_id(
            format!("session_newer_unsaved_{idx:03}"),
            Some(format!("/tmp/newer-unsaved-{idx:03}")),
            Some(format!("Newer Unsaved {idx:03}")),
        );
        session.append_stored_message(crate::session::StoredMessage {
            id: format!("msg-{idx}"),
            role: crate::message::Role::User,
            content: vec![crate::message::ContentBlock::Text {
                text: format!("newer unsaved session {idx:03}"),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
        session.save().expect("save unsaved session");
    }
    invalidate_session_list_cache();

    let sessions = load_sessions().expect("load sessions");
    assert!(
        sessions
            .iter()
            .all(|session| session.id != "session_saved_beyond_scan_limit"),
        "old saved sessions must not bypass the combined recency budget"
    );
}

#[test]
fn load_sessions_preserves_snapshot_saved_when_journal_meta_omits_saved() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let mut session = Session::create_with_id(
        "session_saved_legacy_journal".to_string(),
        Some("/tmp/saved-legacy-journal".to_string()),
        Some("Saved Legacy Journal".to_string()),
    );
    session.mark_saved(Some("Legacy Saved".to_string()));
    session.append_stored_message(crate::session::StoredMessage {
        id: "saved-legacy-msg".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "saved session with old journal metadata".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save saved session");

    let snapshot = crate::session::session_path(&session.id).expect("session path");
    let journal = crate::session::session_journal_path_from_snapshot(&snapshot);
    std::fs::write(
        journal,
        format!(
            r#"{{"meta":{{"updated_at":{}}}}}
"#,
            serde_json::to_string(&chrono::Utc::now()).expect("updated_at json")
        ),
    )
    .expect("write legacy journal");
    invalidate_session_list_cache();

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|session| session.id == "session_saved_legacy_journal")
        .expect("legacy saved session visible");
    assert!(
        loaded.saved,
        "missing journal saved field must not clear snapshot saved state"
    );
}

#[test]
fn saved_metadata_detection_scans_tail_without_full_json_parse() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("session_large_saved.json");
    let large_messages = "x".repeat((super::SAVED_METADATA_TAIL_SCAN_BYTES as usize) + 16_384);
    std::fs::write(
        &path,
        format!(
            r#"{{"id":"session_large_saved","messages":[{{"role":"user","content":"{large_messages}"}}],"saved"  : true}}"#
        ),
    )
    .expect("write session");

    assert!(super::session_snapshot_or_journal_has_saved_metadata(&path));
}

#[test]
fn summary_tracks_newest_message_timestamp_across_roles() {
    let data: SessionMessageSummaryData = serde_json::from_str(
        r#"[
            {"role":"user","content":"hi","timestamp":"2026-01-01T00:00:00Z"},
            {"role":"assistant","content":"later tool reply","timestamp":"2026-01-01T03:00:00Z"},
            {"role":"user","content":"no ts"}
        ]"#,
    )
    .unwrap();
    assert_eq!(
        data.last_message_at.map(|t| t.to_rfc3339()),
        Some("2026-01-01T03:00:00+00:00".to_string())
    );

    let mut base: SessionMessageSummaryData = serde_json::from_str(
        r#"[{"role":"user","content":"a","timestamp":"2026-01-01T00:00:00Z"}]"#,
    )
    .unwrap();
    base.merge(
        serde_json::from_str(
            r#"[{"role":"assistant","content":"b","timestamp":"2026-01-02T00:00:00Z"}]"#,
        )
        .unwrap(),
    );
    assert_eq!(
        base.last_message_at.map(|t| t.to_rfc3339()),
        Some("2026-01-02T00:00:00+00:00".to_string())
    );
}

#[test]
fn preview_keeps_old_user_prompts_past_long_tool_runs() {
    let text = |t: &str| {
        vec![crate::message::ContentBlock::Text {
            text: t.into(),
            cache_control: None,
        }]
    };
    let mut session = Session::create_with_id("session_prompt_cap".into(), None, None);
    session.add_message(Role::User, text("EARLY_PROMPT_MARKER"));
    session.add_message(Role::User, text("DM from pig: not a human prompt"));
    for i in 0..(PREVIEW_MESSAGE_LIMIT + 50) {
        session.add_message(Role::Assistant, text(&format!("reply {i}")));
    }
    let (preview, hidden) = build_messages_preview_with_offset(&session);
    assert_eq!(hidden, 0);
    assert!(
        preview
            .iter()
            .any(|m| m.role == "user" && m.content == "EARLY_PROMPT_MARKER")
    );
    assert!(
        !preview
            .iter()
            .any(|m| m.role == "user" && m.content.starts_with("DM from"))
    );
    assert!(preview.iter().filter(|m| m.role == "assistant").count() <= PREVIEW_MESSAGE_LIMIT);
}
