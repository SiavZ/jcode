// Purpose: Check highlight retention across list replacement and search-mode navigation and deletion keys.
// Invariants: Follow stable IDs after reorder and distinguish held navigation from editing shortcuts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── external: chrono [test]
// └── external: crossterm [test]
use super::*;

#[test]
fn test_reseed_grouped_preserves_selection_and_search() {
    // Build a picker with several sessions, then simulate the user navigating to
    // a specific session and typing a search. A background refresh that reseeds
    // the same data must keep the highlighted session and the active search.
    let sessions: Vec<SessionInfo> = (0..6)
        .map(|i| {
            make_session(
                &format!("session_reseed_{i}"),
                &format!("reseed{i}"),
                false,
                SessionStatus::Closed,
            )
        })
        .collect();
    let mut picker = SessionPicker::new(sessions.clone());

    // Move selection to the third visible session.
    picker.next();
    picker.next();
    let selected_before = picker
        .selected_session()
        .map(|s| s.id.clone())
        .expect("a session should be selected");

    // Activate a search that matches only one session id.
    picker.search_query = "reseed4".to_string();
    picker.search_active = true;
    picker.focus = PaneFocus::Preview;
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    let search_selected = picker
        .selected_session()
        .map(|s| s.id.clone())
        .expect("search should leave a selection");

    // Reseed with the same data (as the async refresh would).
    picker.reseed_grouped(Vec::new(), sessions);

    wait_for_picker_search(&mut picker);
    // Search query, search mode, focus, and the matched selection survive.
    assert_eq!(picker.search_query, "reseed4");
    assert!(picker.search_active);
    assert_eq!(picker.focus, PaneFocus::Preview);
    assert_eq!(
        picker.selected_session().map(|s| s.id.clone()),
        Some(search_selected)
    );

    // Clearing the search restores the full list; the originally highlighted
    // session is still resolvable in the reseeded data.
    picker.search_query.clear();
    picker.search_active = false;
    picker.rebuild_items();
    assert!(
        picker
            .visible_session_iter_for_test()
            .any(|s| s.id == selected_before),
        "previously selected session should still be present after reseed"
    );
}

#[test]
fn test_reseed_grouped_keeps_selection_when_list_changes() {
    // The highlighted session must follow its id even when the refreshed list has
    // a different order / additional sessions (the realistic refresh case).
    let initial: Vec<SessionInfo> = (0..4)
        .map(|i| {
            make_session(
                &format!("session_keep_{i}"),
                &format!("keep{i}"),
                false,
                SessionStatus::Closed,
            )
        })
        .collect();
    let mut picker = SessionPicker::new(initial.clone());
    picker.next(); // select session_keep_1
    let target = picker
        .selected_session()
        .map(|s| s.id.clone())
        .expect("selection");

    // Refreshed list: prepend a brand-new session and keep the rest, changing
    // indices so a naive index-based selection would drift.
    let mut refreshed = vec![make_session(
        "session_keep_new",
        "keepnew",
        false,
        SessionStatus::Closed,
    )];
    refreshed.extend(initial);

    picker.reseed_grouped(Vec::new(), refreshed);

    assert_eq!(
        picker.selected_session().map(|s| s.id.clone()),
        Some(target),
        "selection should follow the session id across a reordered refresh"
    );
}

#[test]
fn test_search_mode_held_ctrl_j_k_navigate_session_list() {
    use crossterm::event::{KeyEvent, KeyEventKind};

    let sessions = (0..5)
        .map(|i| {
            make_session(
                &format!("session_{i}"),
                "match",
                false,
                SessionStatus::Closed,
            )
        })
        .collect();
    let mut picker = SessionPicker::new(sessions);
    picker
        .handle_key_event(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::empty()))
        .unwrap();
    let first = picker.selected_session().unwrap().id.clone();
    for code in [KeyCode::Char('j'), KeyCode::Char('k')] {
        for kind in [
            KeyEventKind::Press,
            KeyEventKind::Repeat,
            KeyEventKind::Repeat,
        ] {
            let before = picker.selected_session().unwrap().id.clone();
            picker
                .handle_key_event(KeyEvent::new_with_kind(code, KeyModifiers::CONTROL, kind))
                .unwrap();
            assert_ne!(picker.selected_session().unwrap().id, before);
            assert!(picker.search_active);
            assert!(picker.search_query.is_empty());
        }
        let before_release = picker.selected_session().unwrap().id.clone();
        picker
            .handle_key_event(KeyEvent::new_with_kind(
                code,
                KeyModifiers::CONTROL,
                KeyEventKind::Release,
            ))
            .unwrap();
        assert_eq!(picker.selected_session().unwrap().id, before_release);
    }
    assert_eq!(picker.selected_session().unwrap().id, first);
}

#[test]
fn test_search_mode_ctrl_j_k_navigate_session_list() {
    let mut newer = make_session("session_newer", "newer", false, SessionStatus::Closed);
    let mut older = make_session("session_older", "older", false, SessionStatus::Closed);
    newer.last_message_time = Utc::now();
    older.last_message_time = Utc::now() - ChronoDuration::minutes(1);
    let mut picker = SessionPicker::new(vec![older, newer]);

    // Enter search mode (both visible sessions still match the empty query).
    picker
        .handle_overlay_key(KeyCode::Char('/'), KeyModifiers::empty())
        .unwrap();
    assert!(picker.search_active);
    let first = picker
        .selected_session()
        .map(|s| s.id.clone())
        .expect("a session is selected on entering search");

    // Ctrl+J moves down the list without typing 'j' into the query.
    picker
        .handle_overlay_key(KeyCode::Char('j'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        picker.search_query.is_empty(),
        "Ctrl+J must not type into search"
    );
    let second = picker
        .selected_session()
        .map(|s| s.id.clone())
        .expect("a session is selected after Ctrl+J");
    assert_ne!(first, second, "Ctrl+J should move the selection down");

    // Ctrl+K moves back up to the original selection.
    picker
        .handle_overlay_key(KeyCode::Char('k'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        picker.search_query.is_empty(),
        "Ctrl+K must not type into search"
    );
    assert_eq!(
        picker.selected_session().map(|s| s.id.clone()),
        Some(first),
        "Ctrl+K should move the selection back up"
    );
}

#[test]
fn test_search_mode_ctrl_backspace_deletes_word() {
    let mut picker = SessionPicker::new(vec![make_session(
        "session_a",
        "a",
        false,
        SessionStatus::Closed,
    )]);
    picker
        .handle_overlay_key(KeyCode::Char('/'), KeyModifiers::empty())
        .unwrap();
    for c in "hello world".chars() {
        picker
            .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    assert_eq!(picker.search_query, "hello world");

    // Ctrl+Backspace deletes the trailing word.
    picker
        .handle_overlay_key(KeyCode::Backspace, KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(picker.search_query, "hello ");

    // The \u{8} alias some terminals send for Ctrl+Backspace also deletes a word.
    picker
        .handle_overlay_key(KeyCode::Char('\u{8}'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.search_query, "");

    // Plain Backspace still deletes a single character.
    for c in "abc".chars() {
        picker
            .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    picker
        .handle_overlay_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.search_query, "ab");
}

#[test]
fn test_search_mode_ctrl_u_clears_query() {
    let mut picker = SessionPicker::new(vec![make_session(
        "session_a",
        "a",
        false,
        SessionStatus::Closed,
    )]);
    picker
        .handle_overlay_key(KeyCode::Char('/'), KeyModifiers::empty())
        .unwrap();
    for c in "needle".chars() {
        picker
            .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    assert_eq!(picker.search_query, "needle");
    picker
        .handle_overlay_key(KeyCode::Char('u'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(picker.search_query, "");
    assert!(
        picker.search_active,
        "Ctrl+U clears text but stays in search"
    );
}
