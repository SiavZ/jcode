// Purpose: Cover daemon name collisions, fork intent, tool duration, remote leases and sparse candidate windows.
// Invariants: Keep inherited text searchable, omit hidden reminders and restore grouping after a lease returns.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn same_named_daemons_keep_their_own_session_groups() {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", root.path());
    let sessions_dir = root.path().join("sessions");
    std::fs::create_dir(&sessions_dir).unwrap();
    let mut registry = crate::registry::ServerRegistry::default();
    for (name, hash) in [("primary", "new"), ("amq", "old")] {
        let id = format!("session_{name}_1770000000000");
        std::fs::write(
            sessions_dir.join(format!("{id}.json")),
            serde_json::to_vec(&serde_json::json!({
                "created_at": chrono::Utc::now(), "updated_at": chrono::Utc::now(),
                "messages": [{"role": "user", "content": [{"type": "text", "text": name}]}]
            }))
            .unwrap(),
        )
        .unwrap();
        registry.register(crate::registry::ServerInfo {
            id: format!("server_garden_{name}"),
            name: "garden".into(),
            icon: "🌷".into(),
            socket: root.path().join(format!("{name}.sock")),
            debug_socket: root.path().join(format!("{name}-debug.sock")),
            git_hash: hash.into(),
            version: "test".into(),
            pid: std::process::id(),
            started_at: chrono::Utc::now().to_rfc3339(),
            sessions: vec![name.into()],
        });
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(registry.save()).unwrap();
    invalidate_session_list_cache();
    let (groups, orphans) = load_sessions_grouped().unwrap();
    assert!(orphans.is_empty());
    assert_eq!(groups.len(), 2);
    for (name, hash) in [("primary", "new"), ("amq", "old")] {
        let group = groups.iter().find(|group| group.git_hash == hash).unwrap();
        assert_eq!(group.sessions.len(), 1);
        assert_eq!(group.sessions[0].short_name, name);
    }
    invalidate_session_list_cache();
}

#[test]
fn picker_token_estimate_counts_each_assistant_prompt_once() {
    let mut data: SessionMessageSummaryData = serde_json::from_str(
        r#"[
        {"role":"user","token_usage":{"input_tokens":999,"output_tokens":999}},
        {"role":"assistant","token_usage":{"prompt_tokens":100,"input_tokens":100,
            "cache_read_input_tokens":60,"cache_creation_input_tokens":10,"output_tokens":7}},
        {"role":"assistant","token_usage":{"prompt_tokens":100,"input_tokens":30,
            "cache_read_input_tokens":60,"cache_creation_input_tokens":10,"output_tokens":3}}
    ]"#,
    )
    .unwrap();
    assert_eq!(data.estimated_tokens, 107 + 103);

    let journal: super::super::native::SessionJournalSummaryEntry = serde_json::from_str(r#"{
        "meta":{"updated_at":"2026-11-13T01:00:00Z","model":"different-model"},
        "append_messages":[
            {"role":"assistant","token_usage":{"input_tokens":100,"cache_read_input_tokens":30,"output_tokens":5}},
            {"role":"assistant","token_usage":{"input_tokens":10,"cache_read_input_tokens":30,
                "cache_creation_input_tokens":20,"output_tokens":4,"response_only":true}},
            {"role":"assistant","token_usage":{"output_tokens":8,"partial":true}},
            {"role":"assistant"}
        ]
    }"#).unwrap();
    data.merge(journal.append_messages);
    assert_eq!(data.estimated_tokens, 210 + 105 + 54 + 8);
}

#[test]
fn picker_token_estimate_saturates_before_and_after_conversion() {
    for usage in [
        serde_json::json!({"prompt_tokens":u64::MAX, "output_tokens":1}),
        serde_json::json!({"cache_read_input_tokens":u64::MAX, "cache_creation_input_tokens":1}),
    ] {
        let rows = serde_json::json!([
            {"role":"assistant", "token_usage":usage},
            {"role":"assistant", "token_usage":{"output_tokens":1}}
        ]);
        let data: SessionMessageSummaryData = serde_json::from_str(&rows.to_string()).unwrap();
        assert_eq!(data.estimated_tokens, usize::MAX);
    }
    let data: SessionMessageSummaryData =
        serde_json::from_str(r#"[{"role":"assistant","token_usage":{"input_tokens":4294967296}}]"#)
            .unwrap();
    assert_eq!(
        data.estimated_tokens,
        usize::try_from(1_u64 << 32).unwrap_or(usize::MAX)
    );
}

#[test]
fn fork_intent_snapshot_uses_first_genuine_request_and_keeps_inherited_search() {
    let mut messages = vec![fork_intent_message("original announcement needle")];
    for _ in 0..500 {
        messages.push(serde_json::json!({"role": "assistant", "content": "inherited reply"}));
    }
    messages.extend([
        fork_intent_message(FORK_INTENT_MARKER),
        fork_intent_message("<system-reminder>injected context</system-reminder>"),
        fork_intent_message("fix penguin session search"),
        fork_intent_message("later request"),
    ]);
    let data: SessionMessageSummaryData =
        serde_json::from_str(&serde_json::Value::Array(messages).to_string()).unwrap();
    assert_eq!(
        data.first_user_prompt.as_deref(),
        Some("fix penguin session search")
    );
    assert_eq!(data.visible_message_count, 503);
    let index = build_classified_search_index("fork", "penguin", "", None, None, &data.search_text);
    assert!(index.contains("original announcement needle"));
    assert!(index.contains("inherited reply"));
}

#[test]
fn fork_intent_journal_resets_across_entries_and_repeated_forks() {
    let temp = tempfile::tempdir().unwrap();
    let snapshot = temp.path().join("fork.json");
    std::fs::write(
        &snapshot,
        serde_json::json!({
            "created_at": "2026-11-13T00:00:00Z",
            "updated_at": "2026-11-13T00:00:00Z",
            "messages": [fork_intent_message("inherited opening")]
        })
        .to_string(),
    )
    .unwrap();
    let journal = session::session_journal_path_from_snapshot(&snapshot);
    let entry = |messages: Vec<serde_json::Value>| {
        serde_json::json!({
            "meta": {"updated_at": "2026-11-13T01:00:00Z"},
            "append_messages": messages
        })
        .to_string()
    };
    let mut lines = vec![entry(vec![fork_intent_message(FORK_INTENT_MARKER)])];
    std::fs::write(&journal, lines.join("\n")).unwrap();
    assert!(
        load_session_summary(&snapshot)
            .unwrap()
            .messages
            .first_user_prompt
            .is_none()
    );
    lines.push(entry(vec![fork_intent_message("first fork request")]));
    std::fs::write(&journal, lines.join("\n")).unwrap();
    assert_eq!(
        load_session_summary(&snapshot)
            .unwrap()
            .messages
            .first_user_prompt
            .as_deref(),
        Some("first fork request")
    );
    lines.push(entry(vec![
        fork_intent_message("inherited intervening request"),
        serde_json::json!({"role": "user", "content": FORK_INTENT_MARKER}),
        fork_intent_message("nested fork request"),
    ]));
    std::fs::write(&journal, lines.join("\n")).unwrap();
    let data = load_session_summary(&snapshot).unwrap().messages;
    assert_eq!(
        data.first_user_prompt.as_deref(),
        Some("nested fork request")
    );
    assert_eq!(data.user_message_count, 4);
    let index = build_classified_search_index("fork", "penguin", "", None, None, &data.search_text);
    assert!(index.contains("inherited opening"));
    assert!(index.contains("first fork request"));
}

#[test]
fn fork_intent_ignores_non_fork_reminders_and_assistant_quotes() {
    let data: SessionMessageSummaryData = serde_json::from_str(
        &serde_json::json!([
            fork_intent_message("original request"),
            fork_intent_message("<system-reminder>ordinary context</system-reminder>"),
            {"role": "assistant", "content": FORK_INTENT_MARKER},
            fork_intent_message("a later request")
        ])
        .to_string(),
    )
    .unwrap();
    assert_eq!(data.first_user_prompt.as_deref(), Some("original request"));
    assert!(!data.saw_fork_marker);
}

#[test]
fn preview_loading_preserves_live_tool_duration_metadata() {
    let mut session = Session::create_with_id("preview_metadata".into(), None, None);
    session.append_stored_message(crate::session::StoredMessage {
        id: "tool-result".into(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::ToolResult {
            tool_use_id: "tool-call".into(),
            content: "completed".into(),
            is_error: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: Some(1250),
        token_usage: None,
    });
    let live = crate::tui::display_messages_from_session(&session);
    let preview = build_messages_preview(&session);
    assert_eq!(preview.len(), live.len());
    let tool = preview.iter().find(|msg| msg.role == "tool").unwrap();
    assert_eq!(tool.duration_secs, Some(1.25));
    for (preview, live) in preview.iter().zip(live) {
        assert_eq!(preview.duration_secs, live.duration_secs);
        assert_eq!(preview.title, live.title);
    }
}

#[test]
fn cloud_sessions_are_loaded_outside_the_recent_window_and_grouped_by_host() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let id = "session_cloudtest_1770000000000";
    let mut session = Session::create_with_id(id.to_string(), None, Some("Cloud work".into()));
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".into(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "Continue my cloud work".into(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save snapshot");
    let mut lease = storage::SessionLease {
        session_id: id.into(),
        epoch: 1,
        away_host: Some("dev-cloud".into()),
        repo_root: Some("/workspace/project".into()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: chrono::Utc::now().to_rfc3339(),
    };
    storage::write_session_lease(&lease).expect("write lease");
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    let mut sessions = Vec::new();
    include_cloud_sessions(&temp.path().join("sessions"), &catchup, &mut sessions);
    assert_eq!(
        sessions.len(),
        1,
        "cloud snapshot is added even without recent candidates"
    );
    assert_eq!(sessions[0].server_name.as_deref(), Some("cloud: dev-cloud"));
    assert!(sessions[0].search_index.contains("cloud dev-cloud"));
    include_cloud_sessions(&temp.path().join("sessions"), &catchup, &mut sessions);
    assert_eq!(sessions.len(), 1, "existing snapshots are not duplicated");

    invalidate_session_list_cache();
    let (groups, orphans) = load_sessions_grouped().expect("group sessions");
    let group = groups
        .iter()
        .find(|group| group.name == "cloud: dev-cloud")
        .expect("cloud group");
    assert_eq!(group.icon, "☁");
    assert!(
        !group.is_running,
        "ownership does not imply remote liveness"
    );
    assert_eq!(group.sessions[0].id, id);
    assert!(!orphans.iter().any(|session| session.id == id));

    lease.away_host = None;
    storage::write_session_lease(&lease).expect("return lease");
    invalidate_session_list_cache();
    let (groups, orphans) = load_sessions_grouped().expect("group returned sessions");
    assert!(!groups.iter().any(|group| group.name == "cloud: dev-cloud"));
    assert!(
        orphans
            .iter()
            .any(|session| session.id == id && session.server_icon.is_none())
    );
}

#[test]
fn cloud_session_discovery_keeps_missing_snapshots_and_ignores_corrupt_leases() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let dir = temp.path().join("session_leases");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("broken.json"), "{").unwrap();
    storage::write_session_lease(&storage::SessionLease {
        session_id: "session_missing_1770000000000".into(),
        epoch: 1,
        away_host: Some("dev-cloud".into()),
        repo_root: None,
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: chrono::Utc::now().to_rfc3339(),
    })
    .unwrap();
    let mut sessions = Vec::new();
    include_cloud_sessions(
        &temp.path().join("sessions"),
        &crate::catchup::CatchupSeenSnapshot::load(),
        &mut sessions,
    );
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "session_missing_1770000000000");
    assert_eq!(sessions[0].message_count, 0);
    assert_eq!(sessions[0].server_name.as_deref(), Some("cloud: dev-cloud"));

    // An empty local migration stub must remain selectable as well.
    let session = Session::create_with_id("session_missing_1770000000000".into(), None, None);
    storage::write_json(
        &crate::session::session_path(&session.id).unwrap(),
        &session,
    )
    .expect("save empty local stub");
    sessions.clear();
    include_cloud_sessions(
        &temp.path().join("sessions"),
        &crate::catchup::CatchupSeenSnapshot::load(),
        &mut sessions,
    );
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].message_count, 0);
    assert!(sessions[0].title.contains("cloud session"));
}

#[test]
fn collect_recent_session_stems_keeps_empty_snapshot_with_journal_history() {
    let temp = tempfile::tempdir().expect("temp dir");
    let stem = "session_alpha_1770000000000";
    write_picker_snapshot(&temp.path().join(format!("{stem}.json")), false);
    std::fs::write(
        temp.path().join(format!("{stem}.journal.jsonl")),
        "{\"append_messages\":[{\"role\":\"user\"}]}",
    )
    .expect("write journal");

    let stems = collect_recent_session_stems(temp.path(), 1).expect("collect stems");
    assert_eq!(stems, vec![stem.to_string()]);
}

#[test]
fn collect_recent_session_stems_expands_candidate_window_past_recent_empty_stubs() {
    let temp = tempfile::tempdir().expect("temp dir");

    for idx in 0..30 {
        let stem = format!("session_empty_{}", 1770000000030u64 - idx as u64);
        write_picker_snapshot(&temp.path().join(format!("{stem}.json")), false);
    }

    let older_stem = "session_full_1770000000000";
    write_picker_snapshot(&temp.path().join(format!("{older_stem}.json")), true);

    let stems = collect_recent_session_stems(temp.path(), 1).expect("collect stems");
    assert_eq!(stems, vec![older_stem.to_string()]);
}

#[test]
fn trivial_hidden_only_snapshot_detector_skips_system_stub() {
    let bytes = br#"{"messages":[{"role":"user","content":[{"type":"text","text":"<system-reminder>boot</system-reminder>"}],"display_role":"system"}]}"#;
    assert!(snapshot_bytes_look_trivial_hidden_only(bytes));
}

#[test]
fn trivial_hidden_only_snapshot_detector_keeps_visible_message() {
    let bytes = br#"{"messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]}"#;
    assert!(!snapshot_bytes_look_trivial_hidden_only(bytes));
}

#[test]
fn trivial_hidden_only_snapshot_detector_keeps_system_plus_visible_message() {
    let bytes = br#"{"messages":[{"role":"user","content":[{"type":"text","text":"<system-reminder>boot</system-reminder>"}],"display_role":"system"},{"role":"assistant","content":[{"type":"text","text":"visible"}]}]}"#;
    assert!(!snapshot_bytes_look_trivial_hidden_only(bytes));
}
