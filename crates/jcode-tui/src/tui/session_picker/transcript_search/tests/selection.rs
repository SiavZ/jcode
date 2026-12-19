// Purpose: Exercise unsampled native text, held results, manual focus overrides, pending indicators and corpus reuse.
// Invariants: Keep preview position stable on late updates and restore the isolated native home after the search.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn native_picker_finds_middle_omitted_from_real_list_index() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    struct HomeGuard(Option<std::ffi::OsString>);
    impl Drop for HomeGuard {
        fn drop(&mut self) {
            if let Some(home) = &self.0 {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
            super::super::super::loading::invalidate_session_list_cache();
        }
    }
    let _home = HomeGuard(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", temp.path());
    super::super::super::loading::invalidate_session_list_cache();
    let id = "session_middleprobe_1770000000000_aaaaaaaaaaaaaaaa";
    let mut session = crate::session::Session::create_with_id(id.into(), None, None);
    // Place the needle outside both the per-message and per-session samples.
    let text = format!(
        "{} nativesearchmiddleplatypus {}",
        "head ".repeat(30_000),
        "tail ".repeat(30_000)
    );
    session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text,
            cache_control: None,
        }],
    );
    session.save().unwrap();
    let sessions = super::super::super::loading::load_sessions().unwrap();
    let info = sessions.into_iter().find(|info| info.id == id).unwrap();
    assert!(!info.search_index.contains("nativesearchmiddleplatypus"));
    let mut picker = SessionPicker::new(vec![info]);
    picker.show_test_sessions = true;
    picker.search_query = "NATIVESEARCHMIDDLEPLATYPUS".into();
    picker.rebuild_items();
    assert!(picker.search_selection.holding());
    wait_for_search(&mut picker);
    assert_eq!(picker.selected_session().unwrap().id, id);
}

#[test]
fn progressive_results_preserve_selected_preview_scroll() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("transcript.jsonl");
    std::fs::write(&path, r#"{"text":"needle"}"#).unwrap();
    let mut direct = external_session("direct", &path);
    direct.search_index = "needle".into();
    let discovered = external_session("discovered", &path);
    let mut picker = SessionPicker::new(vec![direct, discovered]);
    picker.search_query = "needle".into();
    picker.rebuild_items();
    picker
        .transcript_search
        .ranks
        .insert("direct".into(), SearchRank::default());
    picker.rebuild_items();
    assert_eq!(picker.selected_session().unwrap().id, "direct");
    picker.scroll_offset = 17;
    picker.auto_scroll_preview = false;
    wait_for_search(&mut picker);
    assert_eq!(picker.visible_sessions.len(), 2);
    assert_eq!(picker.selected_session().unwrap().id, "direct");
    assert_eq!(picker.scroll_offset, 17);
    assert!(!picker.auto_scroll_preview);
}

fn picker_with_pending_better_match() -> SessionPicker {
    let mut direct = external_session("direct", Path::new("unused"));
    direct.search_index = "needle".into();
    let discovered = external_session("discovered", Path::new("unused"));
    let mut picker = SessionPicker::new(vec![direct, discovered]);
    picker.search_query = "needle".into();
    picker.rebuild_items();
    picker
        .transcript_search
        .ranks
        .insert("direct".into(), SearchRank::default());
    picker.rebuild_items();
    assert_eq!(picker.selected_session().unwrap().id, "direct");
    let (sender, receiver) = mpsc::channel();
    sender
        .send((
            "discovered".into(),
            SearchRank {
                opening_prompt: 10,
                literal: true,
                ..SearchRank::default()
            },
        ))
        .unwrap();
    picker.transcript_search.started_at = None;
    picker.transcript_search.receiver = Some(receiver);
    picker
}

#[test]
fn early_progressive_results_follow_best_match_and_reset_preview() {
    let mut picker = picker_with_pending_better_match();
    picker.scroll_offset = 17;
    picker.auto_scroll_preview = false;
    picker.poll_transcript_search();
    assert_eq!(picker.selected_session().unwrap().id, "discovered");
    assert_eq!(picker.scroll_offset, 0);
    assert!(picker.auto_scroll_preview);
}

#[test]
fn late_progressive_results_reorder_without_switching_or_resetting_preview() {
    let mut picker = picker_with_pending_better_match();
    picker.search_selection.expire_for_test();
    picker.scroll_offset = 17;
    picker.auto_scroll_preview = false;
    picker.poll_transcript_search();
    assert_eq!(picker.selected_session().unwrap().id, "direct");
    assert_eq!(picker.scroll_offset, 17);
    assert!(!picker.auto_scroll_preview);
    assert_eq!(
        picker
            .session_by_ref(picker.visible_sessions[0])
            .unwrap()
            .id,
        "discovered"
    );
}

#[test]
fn manual_navigation_or_preview_scroll_stops_early_best_match_following() {
    for scroll in [false, true] {
        let mut picker = picker_with_pending_better_match();
        if scroll {
            picker.scroll_preview_up(1);
        } else {
            // Even pressing Up at the top means the user has taken control.
            picker.previous();
        }
        picker.poll_transcript_search();
        assert_eq!(picker.selected_session().unwrap().id, "direct");
        assert_eq!(
            picker
                .session_by_ref(picker.visible_sessions[0])
                .unwrap()
                .id,
            "discovered"
        );
    }
}

#[test]
fn pending_search_visually_distinguishes_auto_focus_from_user_control() {
    let mut picker = picker_with_pending_better_match();
    let (sender, receiver) = mpsc::channel();
    picker.transcript_search.receiver = Some(receiver);
    let backend = ratatui::backend::TestBackend::new(100, 12);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    picker.search_selection.show_busy_for_test();
    let mut render = |picker: &mut SessionPicker| {
        terminal
            .draw(|frame| picker.render_session_list_impl(frame, frame.area(), true))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    };
    assert!(render(&mut picker).contains("finding best match"));
    picker.pending_search_submission = Some(crossterm::event::KeyModifiers::empty());
    assert!(render(&mut picker).contains("confirming best match"));
    picker.previous();
    assert!(render(&mut picker).contains("selection held"));
    drop(sender);
    let completed = render(&mut picker);
    assert!(!completed.contains("finding best match"));
    assert!(!completed.contains("searching in background"));
}

#[test]
fn typing_keeps_previous_rows_until_results_arrive_then_releases_them() {
    let temp = tempfile::tempdir().unwrap();
    let mut keep = external_session("keep", &temp.path().join("absent-a.jsonl"));
    keep.search_index = "needle".into();
    let mut drop_me = external_session("drop", &temp.path().join("absent-b.jsonl"));
    drop_me.search_index = "other".into();
    let mut picker = SessionPicker::new(vec![keep, drop_me]);
    let before = picker.visible_sessions.len();
    // A typo has no literal match yet: the list must not blank meanwhile.
    picker.search_query = "nedle".into();
    picker.rebuild_items();
    assert_eq!(picker.visible_sessions.len(), before);
    assert!(picker.search_selection.holding());
    // Enter must not resume a row that belongs to the previous query.
    assert!(picker.queue_search_submission(KeyModifiers::NONE));
    picker.pending_search_submission = None;
    wait_for_search(&mut picker);
    assert!(!picker.search_selection.holding());
    assert_eq!(picker.visible_sessions.len(), 1);
    assert_eq!(picker.selected_session().unwrap().id, "keep");
    // A query nothing matches ends with an empty list, not stale rows.
    picker.search_query = "zzzzqqqq".into();
    picker.rebuild_items();
    assert_eq!(picker.visible_sessions.len(), 1);
    wait_for_search(&mut picker);
    assert!(picker.visible_sessions.is_empty());
    assert!(!picker.search_selection.holding());
}

#[test]
fn unchanged_sessions_share_their_index_across_keystrokes() {
    let temp = tempfile::tempdir().unwrap();
    let mut session = external_session("big", &temp.path().join("absent.jsonl"));
    session.search_index = format!("{} modal", "x".repeat(IMMEDIATE_METADATA_BYTES + 1));
    let mut search = TranscriptSearch::default();
    search.reset("m", std::iter::once(&session));
    let first = search.corpus[0].clone();
    search.reset("mo", std::iter::once(&session));
    assert!(Arc::ptr_eq(&first, &search.corpus[0]));
    assert!(search.candidates.is_empty(), "candidates are worker work");
    session.search_index.push_str(" refreshed");
    search.reset("mod", std::iter::once(&session));
    assert!(!Arc::ptr_eq(&first, &search.corpus[0]));
}
