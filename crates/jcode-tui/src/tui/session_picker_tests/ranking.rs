// Purpose: Check incremental typo recovery, literal and user-prompt ranking and search index refresh after loading.
// Invariants: Wait for progressive results and verify that recent incidental tool mentions do not displace user intent.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── external: chrono [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_filter_matches_recent_message_content() {
    let mut picker = SessionPicker::new(vec![make_session(
        "session_content",
        "content",
        false,
        SessionStatus::Closed,
    )]);

    picker.search_query = "world".to_string();
    picker.rebuild_items();
    assert_eq!(picker.visible_sessions.len(), 1);

    picker.search_query = "not-in-preview".to_string();
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    assert!(picker.visible_sessions.is_empty());
}

#[test]
fn resume_search_recovers_matches_as_typo_query_grows() {
    let mut session = make_session("typo_target", "target", false, SessionStatus::Closed);
    session.search_index = "config deploy".into();
    let mut picker = SessionPicker::new(vec![session]);
    for query in ["c", "co", "coo", "coon", "coonf", "coonfig"] {
        picker.search_query = query.into();
        picker.rebuild_items();
    }
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 1);
    picker.search_query = "deply conifg".into();
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 1);
}

#[test]
fn resume_search_ranks_literal_matches_before_newer_typo_matches() {
    let mut exact = make_session("literal", "literal", false, SessionStatus::Closed);
    exact.search_index = "config deploy".into();
    let mut typo = make_session("typo", "typo", false, SessionStatus::Closed);
    typo.search_index = "conifg deploy".into();
    typo.last_message_time = exact.last_message_time + chrono::Duration::seconds(10);
    let mut picker = SessionPicker::new(vec![typo, exact]);
    picker.search_query = "config".into();
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 2);
    assert_eq!(
        picker
            .session_by_ref(picker.visible_sessions[0])
            .unwrap()
            .id,
        "literal"
    );
}

#[test]
fn resume_search_battery_prompt_outranks_incidental_tool_mentions() {
    let mut whale = make_session("whale", "power-triage", false, SessionStatus::Closed);
    whale.first_user_prompt = Some("Can you help me optimize my BATTERY life?".into());
    whale.search_index = "power-triage can you help me optimize my battery life?".into();
    let mut sessions = vec![whale.clone()];
    for i in 0..97 {
        let mut incidental = make_session(
            &format!("unrelated-{i}"),
            "Health check",
            false,
            SessionStatus::Closed,
        );
        incidental.first_user_prompt = Some("check my niri".into());
        incidental.search_index =
            "health check check my niri tool output battery-notify.desktop".into();
        incidental.last_message_time = whale.last_message_time + chrono::Duration::seconds(i + 1);
        sessions.push(incidental);
    }
    let mut picker = SessionPicker::new(sessions);
    picker.search_query = "battery".into();
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 98);
    assert_eq!(
        picker
            .session_by_ref(picker.visible_sessions[0])
            .unwrap()
            .id,
        "whale"
    );
    picker.search_query.clear();
    picker.rebuild_items();
    assert_eq!(
        picker
            .session_by_ref(picker.visible_sessions[0])
            .unwrap()
            .id,
        "unrelated-96"
    );
}

#[test]
fn test_loading_preview_refreshes_search_index_for_picker_filtering() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let previous_home = jcode_env::var("JCODE_HOME").ok();
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut session = Session::create_with_id(
        "session_preview_search".to_string(),
        Some("/tmp/preview-search".to_string()),
        Some("Preview Search".to_string()),
    );
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "needle hidden outside the initial picker summary".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save_prepared().expect("save session");

    let sessions = load_sessions().expect("load sessions");
    let mut loaded = sessions
        .into_iter()
        .find(|loaded| loaded.id == session.id)
        .expect("saved fixture in picker index");
    loaded.is_debug = false;
    loaded.parent_id = None;
    let mut picker = SessionPicker::new(vec![loaded]);

    picker.ensure_selected_preview_loaded();

    let selected_after = picker
        .selected_session()
        .expect("selected session after preview");
    assert!(selected_after.search_index.contains("needle hidden"));

    picker.search_query = "needle hidden".to_string();
    picker.rebuild_items();
    assert_eq!(picker.visible_sessions.len(), 1);

    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn benchmark_resume_search_reports_incremental_timings() {
    let sessions = (0..500)
        .map(|idx| {
            let mut session = make_session(
                &format!("session_bench_{idx:03}"),
                &format!("bench-{idx:03}"),
                false,
                SessionStatus::Closed,
            );
            session.messages_preview = vec![PreviewMessage {
                role: "user".to_string(),
                content: format!("benchmark transcript content alpha beta zebra-token-{idx:03}"),
                tool_calls: Vec::new(),
                tool_data: None,
                duration_secs: None,
                title: None,
                timestamp: None,
            }];
            session.search_index = build_search_index(
                &session.id,
                &session.short_name,
                &session.title,
                session.working_dir.as_deref(),
                None,
                &session.messages_preview,
            );
            session
        })
        .collect::<Vec<_>>();

    let mut picker = SessionPicker::new(sessions);

    let first_start = std::time::Instant::now();
    picker.search_query = "z".to_string();
    picker.rebuild_items();
    let first_ms = first_start.elapsed().as_secs_f64() * 1000.0;

    let second_start = std::time::Instant::now();
    picker.search_query = "ze".to_string();
    picker.rebuild_items();
    let second_ms = second_start.elapsed().as_secs_f64() * 1000.0;

    let third_start = std::time::Instant::now();
    picker.search_query = "zebra-token-499".to_string();
    picker.rebuild_items();
    let third_ms = third_start.elapsed().as_secs_f64() * 1000.0;

    wait_for_picker_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 1);
    eprintln!(
        "resume search bench: first_char={:.3}ms second_char={:.3}ms full_query={:.3}ms sessions=500",
        first_ms, second_ms, third_ms
    );
}
