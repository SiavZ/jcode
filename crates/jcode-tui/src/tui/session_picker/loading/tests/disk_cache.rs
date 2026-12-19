// Purpose: Compare borrowed and owned grouped list encodings and reload large Unicode indexes and previews.
// Invariants: Verify pointer sharing before serialization and retain both grouped and orphan contents on read.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/tests/disk_cache.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn cached_grouped_sessions_round_trip_from_disk_borrows_inventories() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _scan_limit = EnvVarGuard::set_str("JCODE_SESSION_PICKER_MAX_SESSIONS", "100");
    let _include_saved = EnvVarGuard::set_str("JCODE_SESSION_PICKER_INCLUDE_OLD_SAVED", "0");

    let sessions_dir = temp.path().join("sessions");
    std::fs::create_dir_all(&sessions_dir).expect("create sessions dir");
    let now = chrono::Utc::now();
    let mut session = SessionInfo {
        id: "session_cache_test_1770000000000".to_string(),
        parent_id: None,
        short_name: "cache-test".to_string(),
        icon: "🧪".to_string(),
        title: "Cache test".to_string(),
        message_count: 1,
        user_message_count: 1,
        assistant_message_count: 0,
        created_at: now,
        last_message_time: now,
        last_active_at: Some(now),
        working_dir: Some("/tmp/cache-test".to_string()),
        model: None,
        provider_key: None,
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt: None,
        messages_preview: Vec::new(),
        search_index: "cache test".to_string(),
        server_name: None,
        server_icon: None,
        source: SessionSource::Jcode,
        resume_target: ResumeTarget::JcodeSession {
            session_id: "session_cache_test_1770000000000".to_string(),
        },
        external_path: None,
        user_intention: None,
        todo_statuses: Vec::new(),
    };
    // Large payloads must be serialized in place, not cloned for a cache write.
    session.search_index = "search λ\n".repeat(32 * 1024);
    session.messages_preview.push(PreviewMessage {
        role: "assistant".into(),
        content: "preview 🧪\n".repeat(32 * 1024),
        tool_calls: vec!["tool".into()],
        tool_data: None,
        duration_secs: Some(1.25),
        title: Some("Preview title".into()),
        timestamp: Some(now),
    });
    let cache: GroupedSessionListDiskCache = GroupedSessionListDiskCache {
        version: SESSION_LIST_DISK_CACHE_VERSION,
        generated_at: now,
        sessions_dir,
        scan_limit: session_scan_limit(),
        include_old_saved_sessions: include_old_saved_sessions_on_initial_load(),
        external_sessions: include_external_sessions(),
        server_groups: vec![ServerGroup {
            name: "test-server".into(),
            icon: "🧪".into(),
            version: "test-version".into(),
            git_hash: "test-hash".into(),
            is_running: true,
            sessions: vec![session.clone()],
        }],
        orphan_sessions: vec![session],
    };

    let mut borrowed = grouped_session_list_disk_cache(
        &cache.sessions_dir,
        cache.scan_limit,
        &cache.server_groups,
        &cache.orphan_sessions,
    );
    borrowed.generated_at = cache.generated_at;
    assert!(std::ptr::eq(
        borrowed.server_groups,
        cache.server_groups.as_slice()
    ));
    assert!(std::ptr::eq(
        borrowed.orphan_sessions,
        cache.orphan_sessions.as_slice()
    ));
    for (borrowed_session, original) in borrowed.server_groups[0]
        .sessions
        .iter()
        .chain(borrowed.orphan_sessions.iter())
        .zip(
            cache.server_groups[0]
                .sessions
                .iter()
                .chain(cache.orphan_sessions.iter()),
        )
    {
        assert_eq!(
            borrowed_session.search_index.as_ptr(),
            original.search_index.as_ptr()
        );
        assert_eq!(
            borrowed_session.messages_preview[0].content.as_ptr(),
            original.messages_preview[0].content.as_ptr()
        );
    }
    let expected = serde_json::to_vec(&cache).expect("legacy owned encoding");
    assert_eq!(
        serde_json::to_vec(&borrowed).expect("borrowed encoding"),
        expected
    );
    let decoded: GroupedSessionListDiskCache = serde_json::from_slice(&expected).unwrap();
    assert_eq!(
        decoded.server_groups[0].sessions[0].search_index,
        cache.server_groups[0].sessions[0].search_index
    );
    assert_eq!(
        decoded.orphan_sessions[0].messages_preview[0].content,
        cache.orphan_sessions[0].messages_preview[0].content
    );

    write_grouped_session_list_disk_cache(
        &cache.sessions_dir,
        cache.scan_limit,
        &cache.server_groups,
        &cache.orphan_sessions,
    );
    let (groups, orphans) = load_cached_sessions_grouped().expect("load cache");
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0].sessions[0].search_index,
        cache.server_groups[0].sessions[0].search_index
    );
    assert_eq!(
        orphans[0].messages_preview[0].content,
        cache.orphan_sessions[0].messages_preview[0].content
    );
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, "session_cache_test_1770000000000");
    assert_eq!(orphans[0].title, "Cache test");
}
