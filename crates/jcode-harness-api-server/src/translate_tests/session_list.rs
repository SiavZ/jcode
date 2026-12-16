// Purpose: Exercise record validation, bounded metadata reads, connected users, edit counts and swarm membership.
// Invariants: Only instance-local records and genuine live sessions enter the list.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/metadata.rs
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
fn persisted_metadata_reads_large_transcripts_from_bounded_windows() {
    let home = ScopedJcodeHome::new("bounded-metadata");
    let sessions = home.path.join("sessions");
    std::fs::create_dir_all(&sessions).expect("create sessions directory");
    let path = sessions.join("session_large.json");
    let mut file = std::fs::File::create(&path).expect("create large session");
    write!(
        file,
        "{{\"id\":\"session_large\",\"title\":\"Generated title\",\"messages\":[\""
    )
    .unwrap();
    for _ in 0..(2 * 1024) {
        file.write_all(&[b'x'; 1024]).unwrap();
    }
    write!(
        file,
        "\"],\"working_dir\":\"/workspace/large\",\"custom_title\":\"Pinned title\"}}"
    )
    .unwrap();
    drop(file);

    let metadata = BridgeState::resolve_session_metadata("session_large").expect("metadata");
    assert_eq!(metadata.working_dir.as_deref(), Some("/workspace/large"));
    assert_eq!(metadata.title.as_deref(), Some("Generated title"));
    assert_eq!(metadata.custom_title.as_deref(), Some("Pinned title"));
    assert_eq!(metadata.display_title().as_deref(), Some("Pinned title"));
}

/// A session id becomes a filesystem path, so it must be treated as untrusted.
///
/// The id arrives straight off the wire and is interpolated into
/// `<home>/sessions/<id>.json`. Without validation, a traversal id is a
/// readable path, and `peek_session` returns whatever it finds there.
#[test]
fn a_session_id_cannot_escape_the_sessions_directory() {
    for hostile in [
        "../../../etc/passwd",
        "../.ssh/id_rsa",
        "a/b",
        "a\\b",
        "..",
        "",
        "with space",
        "semi;colon",
    ] {
        assert!(
            BridgeState::session_record_path(hostile).is_none(),
            "`{hostile}` must not resolve to a session record path"
        );
    }
}

#[test]
fn a_plain_session_id_still_resolves() {
    let path = BridgeState::session_record_path("session_otter_1785728596263_80eb5ad6012a1864")
        .expect("a normal session id must resolve");
    assert!(path.ends_with("session_otter_1785728596263_80eb5ad6012a1864.json"));
    assert!(
        path.parent().is_some_and(|dir| dir.ends_with("sessions")),
        "records live in the sessions directory: {}",
        path.display()
    );
}

/// Session records must be read from the *instance's* home, not the user's.
///
/// `launch()` gives an embedded instance its own `JCODE_HOME` precisely so it
/// cannot see the user's work. Reading the user's home directly made
/// `peek_session` return the real transcripts of the jcode the user runs
/// interactively, from a client that was supposed to be sandboxed.
#[test]
fn session_records_are_read_from_the_instance_home() {
    let home = ScopedJcodeHome::new("instance-home");
    let path = BridgeState::session_record_path("session_x_1_a");
    let path = path.expect("a normal session id must resolve");
    assert!(
        path.starts_with(&home.path),
        "JCODE_HOME must scope session records, got {}",
        path.display()
    );
}

#[test]
fn unattached_list_sessions_handles_no_session_candidates() {
    let home = ScopedJcodeHome::new("empty-session-discovery");
    let sessions_dir = home.path.join("sessions");
    let mut state = BridgeState::default();

    // Missing directory, empty directory, and entries that are all filtered out.
    for layout in 0..3 {
        if layout == 1 {
            std::fs::create_dir(&sessions_dir).unwrap();
        } else if layout == 2 {
            std::fs::write(sessions_dir.join("not-a-session.txt"), "ignored").unwrap();
            std::fs::create_dir(sessions_dir.join("directory.json")).unwrap();
        }
        for limit in [None, Some(0), Some(10)] {
            let event = only_reply_event(state.api_request_to_legacy(&json!({
                "req": "list_sessions", "id": 1, "limit": limit,
            })));
            assert_eq!(event, ApiEvent::Sessions { sessions: vec![] });
            assert_eq!(
                only_reply_event(state.api_request_to_legacy(&json!({"req": "ping", "id": 2}))),
                ApiEvent::Pong,
            );
        }
    }

    write_session_record(&home.path, "first_session", &home.path);
    assert_eq!(BridgeState::stored_session_ids(None), ["first_session"]);
}

#[test]
fn user_connections_are_global_independent_and_fresh_in_list_metadata() {
    let home = ScopedJcodeHome::new("global-user-presence");
    for id in [
        "connected-idle",
        "connected-busy",
        "loaded-history",
        "headless",
    ] {
        write_session_record(&home.path, id, &home.path);
    }
    let mut state = BridgeState {
        user_connected_sessions: ["connected-idle".into(), "connected-busy".into()]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let ApiEvent::Sessions { sessions } =
        only_reply_event(state.api_request_to_legacy(&json!({"req":"list_sessions","id":7})))
    else {
        panic!("expected list");
    };
    for session in sessions {
        assert_eq!(
            session.user_connected,
            session.session_id.starts_with("connected-")
        );
        assert_eq!(
            session.status, "idle",
            "connection truth must not overwrite lifecycle/attachment status"
        );
    }
    let ApiEvent::Sessions { sessions: limited } = only_reply_event(
        state.api_request_to_legacy(&json!({"req":"list_sessions","id":9,"limit":0})),
    ) else {
        panic!("expected list");
    };
    assert_eq!(
        limited.len(),
        2,
        "connected idle users survive an empty recency page"
    );
    assert!(limited.iter().all(|session| session.user_connected));
    state.user_connected_sessions.clear();
    let ApiEvent::Sessions { sessions } =
        only_reply_event(state.api_request_to_legacy(&json!({"req":"list_sessions","id":8})))
    else {
        panic!("expected list");
    };
    assert!(sessions.iter().all(|session| !session.user_connected));
    let legacy: SessionInfo =
        serde_json::from_value(json!({"session_id":"legacy","status":"idle"})).unwrap();
    assert!(!legacy.user_connected);
}

#[test]
fn list_sessions_uses_live_connected_working_dir_for_unpersisted_empty_session() {
    let _home = ScopedJcodeHome::new("live-unpersisted-working-dir");
    let mut state = BridgeState {
        user_connected_sessions: ["session_mosquito_live_empty".into()].into_iter().collect(),
        user_connected_session_dirs: [(
            "session_mosquito_live_empty".to_string(),
            "/workspace/jcode-desktop".to_string(),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let ApiEvent::Sessions { sessions } =
        only_reply_event(state.api_request_to_legacy(&json!({"req":"list_sessions","id":11})))
    else {
        panic!("expected sessions reply");
    };
    let live = sessions
        .iter()
        .find(|session| session.session_id == "session_mosquito_live_empty")
        .expect("connected unpersisted session must appear in list_sessions");
    assert!(live.user_connected);
    assert_eq!(
        live.working_dir.as_deref(),
        Some("/workspace/jcode-desktop")
    );
}

#[test]
fn unattached_list_sessions_discovers_all_persisted_records() {
    let home = ScopedJcodeHome::new("persisted-discovery");
    let first_root = home.path.join("first-project");
    let second_root = home.path.join("second-project");
    std::fs::create_dir_all(&first_root).unwrap();
    std::fs::create_dir_all(&second_root).unwrap();
    write_session_record_with_titles(
        &home.path,
        "persisted_one",
        &first_root,
        Some("  Generated first title  "),
        None,
    );
    write_session_record_with_titles(
        &home.path,
        "persisted_two",
        &second_root,
        Some("Generated second title"),
        Some("  Custom second title  "),
    );
    std::fs::write(home.path.join("sessions/not-a-session.txt"), "ignored").unwrap();

    let event = only_reply_event(
        BridgeState::default().api_request_to_legacy(&json!({"req": "list_sessions", "id": 1})),
    );
    let ApiEvent::Sessions { sessions } = event else {
        panic!("expected sessions reply, got {event:?}");
    };
    assert_eq!(
        sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect::<Vec<_>>(),
        ["persisted_one", "persisted_two"]
    );
    assert_eq!(sessions[0].working_dir.as_deref(), first_root.to_str());
    assert_eq!(sessions[1].working_dir.as_deref(), second_root.to_str());
    assert_eq!(sessions[0].title.as_deref(), Some("Generated first title"));
    assert_eq!(sessions[1].title.as_deref(), Some("Custom second title"));
}

#[test]
fn limited_session_list_reads_compact_index_without_transcript_records() {
    let home = ScopedJcodeHome::new("metadata-index");
    assert!(BridgeState::recent_session_index_entries().is_empty());
    let mut connection = Connection::open(home.path.join("session-metadata-v1.sqlite3")).unwrap();
    let transaction = connection.transaction().unwrap();
    for index in 0..100 {
        transaction
            .execute(
                "INSERT INTO recent_sessions (
                     session_id, working_dir, todo_title, saved, updated_at_ms,
                     last_active_at_ms, save_label
                 ) VALUES (?1, '/indexed/project', ?2, ?4, ?3, ?3, ?5)",
                params![
                    format!("indexed_{index:03}"),
                    format!("Indexed goal {index}"),
                    index,
                    index == 99,
                    (index == 99).then_some("investor catch up"),
                ],
            )
            .unwrap();
    }
    transaction.commit().unwrap();

    let event = only_reply_event(
        BridgeState::default()
            .api_request_to_legacy(&json!({"req": "list_sessions", "id": 1, "limit": 100})),
    );
    let ApiEvent::Sessions { sessions } = event else {
        panic!("expected sessions reply, got {event:?}");
    };
    assert_eq!(sessions.len(), 100);
    let newest = sessions
        .iter()
        .find(|session| session.session_id == "indexed_099")
        .expect("indexed newest session");
    assert!(newest.saved);
    assert_eq!(newest.save_label.as_deref(), Some("investor catch up"));
    assert_eq!(newest.updated_at_ms, Some(99));
    assert_eq!(newest.last_active_at_ms, Some(99));
    // A save label is the name the user chose, so it outranks derived titles.
    assert_eq!(newest.title.as_deref(), Some("investor catch up"));
    assert!(
        sessions
            .iter()
            .filter(|session| session.session_id != "indexed_099")
            .all(|session| {
                session
                    .title
                    .as_deref()
                    .is_some_and(|title| title.starts_with("Indexed goal "))
            })
    );
}

#[test]
fn list_and_attach_expose_swarm_ownership_without_nesting_forks() {
    let home = ScopedJcodeHome::new("swarm-sidebar");
    // Keep the runtime override isolated as well, including under test runners
    // that already set JCODE_RUNTIME_DIR.
    let previous_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    struct RuntimeGuard(Option<OsString>);
    impl Drop for RuntimeGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => jcode_env::set_var("JCODE_RUNTIME_DIR", value),
                None => jcode_env::remove_var("JCODE_RUNTIME_DIR"),
            }
        }
    }
    let _runtime = RuntimeGuard(previous_runtime);
    let runtime = home.path.join("runtime");
    jcode_env::set_var("JCODE_RUNTIME_DIR", &runtime);
    let swarm_dir = runtime.join("durable-state/swarm");
    std::fs::create_dir_all(&swarm_dir).unwrap();
    let snapshot_path = swarm_dir.join("swarm.json");
    let snapshot = |status: &str| {
        json!({"updated_at_unix_ms": 1, "members": [
            {"session_id": "child", "report_back_to_session_id": "root", "task_label": "API reviewer", "status": status}
        ]})
    };
    std::fs::write(&snapshot_path, snapshot("running").to_string()).unwrap();
    for id in ["root", "child", "fork"] {
        write_session_record_with_titles(
            &home.path,
            id,
            &home.path,
            Some("Generated"),
            Some("Custom"),
        );
    }
    let fork_path = home.path.join("sessions/fork.json");
    let mut fork: Value = serde_json::from_slice(&std::fs::read(&fork_path).unwrap()).unwrap();
    fork["parent_id"] = json!("root");
    std::fs::write(fork_path, fork.to_string()).unwrap();
    let mut state = BridgeState::default();
    let list = |state: &mut BridgeState| {
        let ApiEvent::Sessions { sessions } = only_reply_event(
            state.api_request_to_legacy(&json!({"req": "list_sessions", "id": 1})),
        ) else {
            panic!("expected sessions")
        };
        sessions
    };
    let sessions = list(&mut state);
    let child = sessions.iter().find(|s| s.session_id == "child").unwrap();
    assert_eq!(child.parent_session_id.as_deref(), Some("root"));
    assert_eq!(child.agent_label.as_deref(), Some("API reviewer"));
    assert_eq!(child.swarm_status.as_deref(), Some("running"));
    assert_eq!(child.title.as_deref(), Some("Custom"));
    assert!(
        sessions
            .iter()
            .filter(|s| s.session_id != "child")
            .all(|s| s.parent_session_id.is_none() && s.swarm_status.is_none())
    );
    std::fs::write(&snapshot_path, snapshot("completed").to_string()).unwrap();
    let sessions = list(&mut state);
    assert_eq!(
        sessions
            .iter()
            .find(|s| s.session_id == "child")
            .unwrap()
            .swarm_status
            .as_deref(),
        Some("completed")
    );

    let out = state
        .api_request_to_legacy(&json!({"req": "attach_session", "id": 2, "session_id": "child"}));
    let Outbound::Legacy(probe) = &out[1] else {
        panic!("expected state probe")
    };
    let frames = state.legacy_event_to_api(
        &json!({"type": "state", "id": probe["id"], "session_id": "child", "is_processing": false}),
    );
    let ApiEvent::Attached { session } = &frames[0].event else {
        panic!("expected attach")
    };
    assert_eq!(session.parent_session_id.as_deref(), Some("root"));
    assert_eq!(session.agent_label.as_deref(), Some("API reviewer"));
    assert_eq!(session.swarm_status.as_deref(), Some("completed"));

    std::fs::remove_file(snapshot_path).unwrap();
    assert!(
        list(&mut state)
            .iter()
            .all(|s| s.parent_session_id.is_none() && s.swarm_status.is_none())
    );
}

#[test]
fn session_list_exposes_durable_edit_stats_without_phantom_sidecar_sessions() {
    let home = ScopedJcodeHome::new("edit-stats-list");
    write_session_record(&home.path, "session_edits", Path::new("/workspace"));
    let stats = jcode_harness_api::SessionEditStats {
        added: 42,
        removed: 9,
        approximate: false,
    };
    jcode_harness_api::record_session_edit(&home.path.join("sessions"), "session_edits", stats)
        .unwrap();
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req":"list_sessions","id":77}));
    let Outbound::Reply(frame) = &out[0] else {
        panic!("expected direct reply")
    };
    let ApiEvent::Sessions { sessions } = &frame.event else {
        panic!("expected sessions")
    };
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_id, "session_edits");
    assert_eq!(sessions[0].edit_stats, Some(stats));
    // Repeated refresh reads the updated sidecar, without a daemon restart.
    jcode_harness_api::record_session_edit(&home.path.join("sessions"), "session_edits", stats)
        .unwrap();
    let out = state.api_request_to_legacy(&json!({"req":"list_sessions","id":78}));
    let Outbound::Reply(frame) = &out[0] else {
        panic!("expected direct reply")
    };
    let ApiEvent::Sessions { sessions } = &frame.event else {
        panic!("expected sessions")
    };
    assert_eq!(sessions[0].edit_stats.unwrap().added, 84);
}
