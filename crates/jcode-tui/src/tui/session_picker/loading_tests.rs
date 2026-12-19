// Purpose: Exercise recency limits, forced refresh, immediate recovery, cloud failure and cache option compatibility.
// Invariants: Serialize environment overrides and keep the original-transcript diagnostic ignored.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/window_closures.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-config-types/src/display.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

fn fork_intent_message(text: &str) -> serde_json::Value {
    serde_json::json!({"role": "user", "content": [{"type": "text", "text": text}]})
}

const FORK_INTENT_MARKER: &str = "<system-reminder>\nThis session was forked (split) from session flamingo (session_flamingo) by the user.\n</system-reminder>";

#[test]
#[ignore = "local diagnostic: requires the original penguin and elephant transcripts in ~/.jcode"]
fn fork_intent_real_penguin_render_search_outranks_desktop_bug() {
    let _env_lock = crate::storage::lock_test_env();
    let home = jcode_env::var_os("HOME").expect("HOME for original saved sessions");
    let jcode_home = std::path::PathBuf::from(home).join(".jcode");
    let _home = EnvVarGuard::set_path("JCODE_HOME", &jcode_home);
    let sessions_dir = jcode_home.join("sessions");
    let penguin_id = "session_penguin_1794616386487_ec4bb97f1d9ce08c";
    let elephant_id = "session_elephant_1794614106072_b84529326a638ee9";
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    let penguin = parse_jcode_session_info(&sessions_dir, penguin_id, &catchup)
        .expect("original saved penguin transcript");
    let elephant = parse_jcode_session_info(&sessions_dir, elephant_id, &catchup)
        .expect("original saved Desktop rendering bug transcript");
    let first_prompt = penguin.first_user_prompt.clone();
    assert!(
        first_prompt.as_deref().is_some_and(|prompt| {
            prompt.starts_with("okay i need a launch video.")
                && prompt.contains("faithful renders of jcode")
        }),
        "penguin must use its fork-local video request, first_prompt={first_prompt:?}"
    );

    let mut picker = super::super::SessionPicker::new(vec![elephant, penguin]);
    picker.search_query = "render".into();
    picker.rebuild_items();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while picker.transcript_search.pending() {
        assert!(
            std::time::Instant::now() < deadline,
            "render search timed out: penguin={:?}, elephant={:?}, first_prompt={first_prompt:?}",
            picker.transcript_search.rank(penguin_id),
            picker.transcript_search.rank(elephant_id),
        );
        picker.poll_transcript_search();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let visible: Vec<_> = picker
        .visible_sessions
        .iter()
        .map(|reference| picker.session_by_ref(*reference).unwrap().id.clone())
        .collect();
    let penguin_position = visible.iter().position(|id| id == penguin_id);
    let elephant_position = visible.iter().position(|id| id == elephant_id);
    assert!(
        matches!((penguin_position, elephant_position), (Some(p), Some(e)) if p < e),
        "render ranking: visible={visible:?}, penguin={:?}, elephant={:?}, first_prompt={first_prompt:?}",
        picker.transcript_search.rank(penguin_id),
        picker.transcript_search.rank(elephant_id),
    );
}

use std::path::Path;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }

    fn set_str(key: &'static str, value: &str) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev.take() {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

fn write_picker_snapshot(path: &Path, has_messages: bool) {
    let body = if has_messages {
        "{\"messages\":[{\"role\":\"user\"}]}"
    } else {
        "{\"messages\": []}"
    };
    std::fs::write(path, body).expect("write picker snapshot");
}

#[test]
fn global_recency_budget_merges_sources_without_counting_test_sessions() {
    let make = |id: &str, age: i64, source: SessionSource, debug: bool| {
        let now = chrono::Utc::now() - chrono::Duration::seconds(age);
        SessionInfo {
            id: id.into(),
            parent_id: None,
            short_name: id.into(),
            icon: String::new(),
            title: id.into(),
            message_count: 1,
            user_message_count: 1,
            assistant_message_count: 0,
            created_at: now,
            last_message_time: now,
            last_active_at: Some(now),
            working_dir: None,
            model: None,
            provider_key: None,
            is_canary: false,
            is_debug: debug,
            saved: id == "old-saved",
            save_label: None,
            status: SessionStatus::Closed,
            needs_catchup: false,
            estimated_tokens: 0,
            first_user_prompt: None,
            messages_preview: Vec::new(),
            search_index: String::new(),
            server_name: None,
            server_icon: None,
            source,
            resume_target: ResumeTarget::JcodeSession {
                session_id: id.into(),
            },
            external_path: None,
            user_intention: None,
            todo_statuses: Vec::new(),
        }
    };
    let mut sessions = vec![
        make("old-claude", 100, SessionSource::ClaudeCode, false),
        make("new-jcode", 1, SessionSource::Jcode, false),
        make("test", 0, SessionSource::Jcode, true),
        make("new-codex", 2, SessionSource::Codex, false),
        make("old-saved", 90, SessionSource::Jcode, false),
    ];
    limit_sessions_by_recency(&mut sessions, 2);
    let visible: Vec<_> = sessions
        .iter()
        .filter(|s| !s.is_debug)
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(visible, ["new-jcode", "new-codex"]);
    assert!(sessions.iter().any(|s| s.id == "test"));

    let mut sessions: Vec<_> = (0..501)
        .map(|i| make(&format!("jcode-{i}"), i, SessionSource::Jcode, false))
        .chain([make("older-codex", 1000, SessionSource::Codex, false)])
        .collect();
    limit_sessions_by_recency(&mut sessions, super::super::DEFAULT_SESSION_SCAN_LIMIT);
    assert_eq!(sessions.len(), 500);
    assert!(sessions.iter().all(|s| s.source == SessionSource::Jcode));
}

#[test]
fn grouped_refresh_bypasses_fresh_in_process_session_cache() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let sessions_dir = temp.path().join("sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    invalidate_session_list_cache();
    let _initial = load_sessions().expect("populate in-process cache");

    let id = "session_justclosed_1770000000000";
    std::fs::write(sessions_dir.join(format!("{id}.json")), serde_json::to_vec(&serde_json::json!({
        "created_at": chrono::Utc::now(), "updated_at": chrono::Utc::now(),
        "messages": [{"role": "user", "content": [{"type": "text", "text": "recover this session"}]}]
    })).unwrap()).unwrap();
    // Ordinary callers still use the fresh cache. The explicit refresh must not.
    assert!(!load_sessions().unwrap().iter().any(|s| s.id == id));
    let (groups, orphans) = load_sessions_grouped().expect("forced grouped refresh");
    assert!(
        orphans
            .iter()
            .chain(groups.iter().flat_map(|g| g.sessions.iter()))
            .any(|s| s.id == id)
    );
    invalidate_session_list_cache();
}

#[test]
fn recently_closed_session_is_sent_before_cache_and_not_rolled_back() {
    let _env_lock = crate::storage::lock_test_env();
    let _account = EnvVarGuard::set_str("JCODE_API_KEY", "");
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _limit = EnvVarGuard::set_str("JCODE_SESSION_PICKER_MAX_SESSIONS", "50");
    let dir = temp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let id = "session_recovered_1770000000000";
    let path = dir.join(format!("{id}.json"));
    let write_snapshot =
        |title: &str| {
            std::fs::write(&path, serde_json::to_vec(&serde_json::json!({
            "title": title, "created_at": chrono::Utc::now(), "updated_at": chrono::Utc::now(),
            "messages": [{"role": "user", "content": [{"type": "text", "text": "recover me"}]}]
        })).unwrap()).unwrap();
        };
    write_snapshot("Stale title");
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    let stale = parse_jcode_session_info(&dir, id, &catchup).unwrap();
    write_grouped_session_list_disk_cache(&dir, session_scan_limit(), &[], &[stale]);
    write_snapshot("Latest title");
    // The full historical scan must not displace a just-closed transcript
    // when newer sessions exhaust its bounded candidate budget.
    std::thread::sleep(Duration::from_millis(10));
    let newer = std::fs::read(&path).unwrap();
    for index in 0..55 {
        std::fs::write(dir.join(format!("session_newer_{index}.json")), &newer).unwrap();
    }
    assert!(
        !load_sessions_inner(true)
            .unwrap()
            .iter()
            .any(|s| s.id == id)
    );
    session::record_window_closed(id);
    let (sender, receiver) = std::sync::mpsc::channel();
    send_session_list_updates_with_discovery(sender, true, || Ok(true));
    for _ in 0..3 {
        let super::super::SessionListUpdate::Cached((groups, orphans)) = receiver.recv().unwrap()
        else {
            panic!("recent recovery and cache must precede the history refresh");
        };
        let recovered: Vec<_> = orphans
            .iter()
            .chain(groups.iter().flat_map(|g| g.sessions.iter()))
            .filter(|s| s.id == id)
            .collect();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].title, "Latest title");
    }
    let super::super::SessionListUpdate::Fresh(Ok((groups, orphans))) = receiver.recv().unwrap()
    else {
        panic!("expected final fresh list");
    };
    assert!(
        orphans
            .iter()
            .chain(groups.iter().flat_map(|g| g.sessions.iter()))
            .any(|s| s.id == id),
        "bounded history scan must retain recovered session"
    );
    invalidate_session_list_cache();
}

#[test]
fn failed_cloud_refresh_warns_without_discarding_local_or_last_good_cloud_rows() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let local_id = "session_cloud_failure_local";
    let mut session = Session::create_with_id(local_id.into(), None, Some("Local work".into()));
    session.add_message(
        Role::User,
        vec![crate::message::ContentBlock::Text {
            text: "Keep this local session usable".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    let cloud_id = "session_cloud_failure_cached";
    let lease = storage::SessionLease {
        session_id: cloud_id.into(),
        epoch: 5,
        away_host: Some("jcode-cloud".into()),
        repo_root: Some("/cloud/cached".into()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: "2026-11-08T05:00:00Z".into(),
    };
    storage::write_session_lease(&lease).unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    send_session_list_updates_with_discovery(sender, true, || {
        anyhow::bail!("synthetic account failure")
    });
    let mut warning_seen = false;
    let mut fresh_seen = false;
    for update in receiver {
        match update {
            super::super::SessionListUpdate::CloudUnavailable(warning) => {
                assert!(warning.contains("Reopen /resume"));
                warning_seen = true;
            }
            super::super::SessionListUpdate::Fresh(result) => {
                assert!(
                    warning_seen,
                    "explain incomplete discovery before ending refresh"
                );
                let (groups, orphans) = result.unwrap();
                let ids: HashSet<_> = groups
                    .iter()
                    .flat_map(|g| g.sessions.iter())
                    .chain(orphans.iter())
                    .map(|s| s.id.as_str())
                    .collect();
                assert!(ids.contains(local_id));
                assert!(ids.contains(cloud_id));
                fresh_seen = true;
            }
            _ => {}
        }
    }
    assert!(warning_seen && fresh_seen);
    assert_eq!(storage::read_session_lease(cloud_id), Some(lease));
    invalidate_session_list_cache();
}

/// Regression tests for issue #674: the picker must be able to list only
/// jcode's own sessions, and toggling that must not be masked by either cache.
mod external_session_opt_out {
    use super::super::{GroupedSessionListDiskCache, session_list_disk_cache_is_usable};
    use std::path::{Path, PathBuf};

    fn disk_cache(dir: &Path, external_sessions: bool) -> GroupedSessionListDiskCache {
        GroupedSessionListDiskCache {
            version: super::super::SESSION_LIST_DISK_CACHE_VERSION,
            generated_at: chrono::Utc::now(),
            sessions_dir: dir.to_path_buf(),
            scan_limit: 50,
            include_old_saved_sessions: super::super::include_old_saved_sessions_on_initial_load(),
            external_sessions,
            server_groups: Vec::new(),
            orphan_sessions: Vec::new(),
        }
    }

    #[test]
    fn disk_cache_written_with_externals_is_rejected_after_opting_out() {
        let dir = PathBuf::from("/tmp/jcode-test-sessions");
        let cache = disk_cache(&dir, true);

        assert!(
            session_list_disk_cache_is_usable(&cache, &dir, 50, true),
            "same setting -> reusable"
        );
        assert!(
            !session_list_disk_cache_is_usable(&cache, &dir, 50, false),
            "opting out must not be served a cache that still contains other CLIs' sessions"
        );
    }

    #[test]
    fn disk_cache_written_without_externals_is_rejected_after_opting_back_in() {
        let dir = PathBuf::from("/tmp/jcode-test-sessions");
        let cache = disk_cache(&dir, false);

        assert!(session_list_disk_cache_is_usable(&cache, &dir, 50, false));
        assert!(
            !session_list_disk_cache_is_usable(&cache, &dir, 50, true),
            "opting back in must trigger a rescan"
        );
    }

    /// An older cache file has no `external_sessions` field; it was written
    /// with externals included, so it must deserialize that way.
    #[test]
    fn legacy_disk_cache_without_the_field_defaults_to_externals_included() {
        let json = serde_json::json!({
            "version": super::super::SESSION_LIST_DISK_CACHE_VERSION,
            "generated_at": chrono::Utc::now(),
            "sessions_dir": "/tmp/jcode-test-sessions",
            "scan_limit": 50,
            "include_old_saved_sessions": false,
            "server_groups": [],
            "orphan_sessions": []
        });
        let cache: GroupedSessionListDiskCache =
            serde_json::from_value(json).expect("legacy cache must still parse");
        assert!(cache.external_sessions);
    }

    /// The config default must keep today's behavior (externals shown).
    #[test]
    fn external_sessions_default_is_on() {
        assert!(jcode_config_types::DisplayConfig::default().external_sessions);
    }
}

#[path = "loading_scope_tests.rs"]
mod loading_scope;

#[path = "loading_tests_additional_tests.rs"]
mod additional_fork_intent_snapshot_uses_first_genuine_request_and_keeps_inherited_search;

#[path = "loading/tests/benchmarks.rs"]
mod benchmarks;
#[path = "loading/tests/disk_cache.rs"]
mod disk_cache;
#[path = "loading/tests/external.rs"]
mod external_sessions;
#[path = "loading/tests/native.rs"]
mod native_sessions;
#[path = "loading/tests/opencode.rs"]
mod opencode_sessions;
#[path = "loading/tests/search.rs"]
mod search;
