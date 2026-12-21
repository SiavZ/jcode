// Purpose: Verify archive reversibility, bookmark visibility and first-prompt title backfill.
// Invariants: Connected users remain visible and indexed titles are derived once.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/retention.rs
// ├── crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: rusqlite [test]
// ├── external: serde_json [test]
// └── external: std [test]

use super::*;
use rusqlite::{Connection, params};

#[test]
fn retention_never_archives_users_connected_in_other_windows() {
    let home = ScopedJcodeHome::new("connected-retention");
    let old_time = SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    for id in ["old-connected", "old-disconnected"] {
        let path = write_session_record(&home.path, id, &home.path);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old_time))
            .unwrap();
    }
    let mut state = BridgeState {
        user_connected_sessions: ["old-connected".into()].into_iter().collect(),
        ..Default::default()
    };
    only_reply_event(state.api_request_to_legacy(
        &json!({"req":"set_retention_policy","id":1,"archive_after_days":1}),
    ));
    let ApiEvent::Sessions { sessions } = only_reply_event(
        state.api_request_to_legacy(&json!({"req":"list_sessions","id":2,"include_archived":true})),
    ) else {
        panic!("expected list");
    };
    let connected = sessions
        .iter()
        .find(|session| session.session_id == "old-connected")
        .unwrap();
    assert!(connected.user_connected);
    assert!(!connected.archived);
    assert!(
        sessions
            .iter()
            .find(|session| session.session_id == "old-disconnected")
            .unwrap()
            .archived
    );
}

#[test]
fn archive_restore_and_retention_are_reversible_and_owner_only() {
    let home = ScopedJcodeHome::new("archive");
    let root = home.path.join("project");
    std::fs::create_dir_all(&root).unwrap();
    write_session_record(&home.path, "recent_session", &root);
    let old_record = write_session_record(&home.path, "old_session", &root);
    let old_time = SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    std::fs::File::options()
        .write(true)
        .open(&old_record)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(old_time))
        .unwrap();

    let mut state = BridgeState::default();
    assert!(matches!(
        only_reply_event(state.api_request_to_legacy(&json!({
            "req": "archive_session",
            "id": 1,
            "session_id": "recent_session"
        }))),
        ApiEvent::Ok
    ));
    let ApiEvent::Sessions { sessions } =
        only_reply_event(state.api_request_to_legacy(&json!({"req": "list_sessions", "id": 2})))
    else {
        panic!("expected sessions");
    };
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id, "old_session");

    assert!(matches!(
        only_reply_event(state.api_request_to_legacy(&json!({
            "req": "restore_session",
            "id": 3,
            "session_id": "recent_session"
        }))),
        ApiEvent::Ok
    ));
    assert!(matches!(
        only_reply_event(state.api_request_to_legacy(&json!({
            "req": "set_retention_policy",
            "id": 4,
            "archive_after_days": 1
        }))),
        ApiEvent::Ok
    ));

    let ApiEvent::Sessions { sessions } = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "list_sessions",
        "id": 5,
        "include_archived": true
    }))) else {
        panic!("expected sessions");
    };
    let old = sessions
        .iter()
        .find(|session| session.session_id == "old_session")
        .expect("old session remains restorable");
    assert!(old.archived);
    assert!(old.archived_at_ms.is_some());
    let recent = sessions
        .iter()
        .find(|session| session.session_id == "recent_session")
        .expect("restored session is listed");
    assert!(!recent.archived);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.path.join("sdk-archive.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let home_mode = std::fs::metadata(&home.path).unwrap().permissions().mode() & 0o777;
        assert_eq!(home_mode, 0o700);
    }
}

#[test]
fn rebuilding_session_index_preserves_old_pins_and_labels_on_refresh() {
    let home = ScopedJcodeHome::new("bootstrap-pins");
    let directory = home.path.join("sessions");
    std::fs::create_dir_all(&directory).unwrap();
    for (index, id) in ["old_pin", "recent", "newest"].into_iter().enumerate() {
        let path = directory.join(format!("{id}.json"));
        let mut file = std::fs::File::create(path).unwrap();
        let record = json!({
            "title": id,
            "saved": index == 0,
            "save_label": (index == 0).then_some("Planning"),
        });
        serde_json::to_writer(&mut file, &record).unwrap();
        file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(100 + index as u64))
            .unwrap();
    }

    // First populate the index from disk, then read it on a new connection
    // with a recency page that would normally exclude the oldest record.
    for limit in [3, 2] {
        let event = only_reply_event(
            BridgeState::default()
                .api_request_to_legacy(&json!({"req":"list_sessions", "id":1, "limit":limit})),
        );
        let ApiEvent::Sessions { sessions } = event else {
            panic!("expected sessions reply, got {event:?}");
        };
        assert_eq!(sessions.len(), limit);
        let pin = sessions.iter().find(|s| s.session_id == "old_pin").unwrap();
        assert!(pin.saved);
        assert_eq!(pin.save_label.as_deref(), Some("Planning"));
        assert_eq!(pin.title.as_deref(), Some("Planning"));
        assert!(
            sessions
                .iter()
                .any(|s| s.session_id == "newest" && !s.saved)
        );
    }

    // An archived bookmark must not take the last visible slot.
    let mut archive = archive::ArchiveState::default();
    archive.sessions.insert("old_pin".into(), 42);
    BridgeState::save_archive_state(&archive).unwrap();
    for (limit, include_archived, expected) in [
        (1, false, Some("newest")),
        (1, true, Some("old_pin")),
        (0, true, None),
    ] {
        let event = only_reply_event(BridgeState::default().api_request_to_legacy(&json!({
            "req":"list_sessions", "id":2, "limit":limit, "include_archived":include_archived,
        })));
        let ApiEvent::Sessions { sessions } = event else {
            panic!("expected sessions reply, got {event:?}");
        };
        assert_eq!(sessions.len(), limit);
        assert_eq!(sessions.first().map(|s| s.session_id.as_str()), expected);
    }
}

#[test]
fn session_list_recovers_save_label_missing_from_older_index_rows() {
    let home = ScopedJcodeHome::new("save-label-fallback");
    let sessions_dir = home.path.join("sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    std::fs::write(
        sessions_dir.join("session_labelled.json"),
        json!({
            "title": "Fundraising catch-up",
            "messages": [{"role": "user", "content": "hello"}],
            "saved": true,
            "save_label": "investor catch up work",
        })
        .to_string(),
    )
    .unwrap();
    assert!(BridgeState::recent_session_index_entries().is_empty());
    let connection = Connection::open(home.path.join("session-metadata-v1.sqlite3")).unwrap();
    connection
        .execute(
            "INSERT INTO recent_sessions (session_id, generated_title, saved, updated_at_ms)
             VALUES ('session_labelled', 'Fundraising catch-up', 1, 5)",
            [],
        )
        .unwrap();

    let event = only_reply_event(
        BridgeState::default().api_request_to_legacy(&json!({"req": "list_sessions", "id": 1})),
    );
    let ApiEvent::Sessions { sessions } = event else {
        panic!("expected sessions reply, got {event:?}");
    };
    let labelled = sessions
        .iter()
        .find(|session| session.session_id == "session_labelled")
        .expect("labelled session listed");
    assert!(labelled.saved);
    assert_eq!(
        labelled.save_label.as_deref(),
        Some("investor catch up work")
    );
}

#[test]
fn limited_session_list_always_includes_saved_sessions() {
    let home = ScopedJcodeHome::new("saved-beyond-limit");
    assert!(BridgeState::recent_session_index_entries().is_empty());
    let connection = Connection::open(home.path.join("session-metadata-v1.sqlite3")).unwrap();
    for index in 0..5 {
        connection
            .execute(
                "INSERT INTO recent_sessions (session_id, saved, save_label, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    format!("indexed_{index}"),
                    index == 0,
                    (index == 0).then_some("old bookmark"),
                    index,
                ],
            )
            .unwrap();
    }

    let event = only_reply_event(
        BridgeState::default()
            .api_request_to_legacy(&json!({"req": "list_sessions", "id": 1, "limit": 2})),
    );
    let ApiEvent::Sessions { sessions } = event else {
        panic!("expected sessions reply, got {event:?}");
    };
    let saved = sessions
        .iter()
        .find(|session| session.session_id == "indexed_0")
        .expect("saved session beyond the limit is listed");
    assert_eq!(saved.save_label.as_deref(), Some("old bookmark"));
}

#[test]
fn untitled_indexed_sessions_are_named_after_their_first_prompt_once() {
    let home = ScopedJcodeHome::new("first-prompt-title");
    std::fs::create_dir_all(home.path.join("sessions")).unwrap();
    std::fs::write(
        home.path.join("sessions/session_fox_1_aa.json"),
        json!({
            "id": "session_fox_1_aa",
            "title": null,
            "messages": [
                {"id": "m0", "role": "user", "content": [{"type": "text", "text": "<system-reminder>\n# Session Context\n</system-reminder>"}]},
                {"id": "m1", "role": "user", "display_role": "background_task", "content": [{"type": "text", "text": "background done"}]},
                {"id": "m2", "role": "user", "content": [{"type": "text", "text": "<transcription>\nRename the   sidebar rows\n</transcription>"}]},
                {"id": "m3", "role": "user", "content": [{"type": "text", "text": "later prompt"}]}
            ]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.path.join("sessions/session_owl_2_bb.json"),
        json!({"id": "session_owl_2_bb", "title": null, "messages": []}).to_string(),
    )
    .unwrap();
    std::fs::write(
        home.path.join("sessions/session_owl_2_bb.journal.jsonl"),
        format!(
            "{}\n",
            json!({"meta": {}, "append_messages": [{"id": "j1", "role": "user", "content": [{"type": "text", "text": "Journal prompt"}]}]})
        ),
    )
    .unwrap();
    assert!(BridgeState::recent_session_index_entries().is_empty());
    let connection = Connection::open(home.path.join("session-metadata-v1.sqlite3")).unwrap();
    for (id, at) in [("session_fox_1_aa", 2), ("session_owl_2_bb", 1)] {
        connection
            .execute(
                "INSERT INTO recent_sessions (session_id, updated_at_ms) VALUES (?1, ?2)",
                params![id, at],
            )
            .unwrap();
    }

    let list = || {
        let event = only_reply_event(
            BridgeState::default()
                .api_request_to_legacy(&json!({"req": "list_sessions", "id": 1, "limit": 10})),
        );
        let ApiEvent::Sessions { sessions } = event else {
            panic!("expected sessions reply, got {event:?}");
        };
        sessions
            .into_iter()
            .map(|session| (session.session_id, session.title))
            .collect::<BTreeMap<_, _>>()
    };
    let titles = list();
    assert_eq!(
        titles["session_fox_1_aa"].as_deref(),
        Some("Rename the sidebar rows")
    );
    assert_eq!(
        titles["session_owl_2_bb"].as_deref(),
        Some("Journal prompt")
    );
    let cached: String = connection
        .query_row(
            "SELECT generated_title FROM recent_sessions WHERE session_id = 'session_fox_1_aa'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cached, "Rename the sidebar rows");
    // A cached title is served without rescanning the transcript.
    std::fs::write(
        home.path.join("sessions/session_fox_1_aa.json"),
        json!({"id": "session_fox_1_aa", "title": null, "messages": [
            {"id": "x", "role": "user", "content": [{"type": "text", "text": "different"}]}
        ]})
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        list()["session_fox_1_aa"].as_deref(),
        Some("Rename the sidebar rows")
    );
}
