// Purpose: Exercise editing, filter changes and focus through loading, cached and fresh updates.
// Invariants: Keep explicit query and source choices across reseeding and preserve list focus after Tab.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn test_search_typing_while_loading_survives_reseed_and_filters() {
    let mut picker = SessionPicker::loading();
    picker.focus_search_input();
    for c in "quota".chars() {
        let action = picker
            .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
        assert!(
            matches!(action, OverlayAction::Continue),
            "'{c}' must not close the loading picker"
        );
    }
    picker
        .handle_overlay_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();
    picker
        .handle_overlay_key(KeyCode::Char('a'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.search_query, "quota");

    let quota = make_session("session_quota", "quota", false, SessionStatus::Closed);
    let other = make_session("session_other", "other", false, SessionStatus::Closed);
    picker.reseed_grouped(Vec::new(), vec![quota, other]);

    assert!(picker.loading_message.is_none());
    assert_eq!(picker.search_query, "quota");
    assert!(picker.search_active);
    wait_for_picker_search(&mut picker);
    assert_eq!(visible_ids(&picker), vec!["session_quota".to_string()]);
}

#[test]
fn test_loading_picker_esc_clears_query_then_closes() {
    let mut picker = SessionPicker::loading();
    picker.focus_search_input();
    picker
        .handle_overlay_key(KeyCode::Char('x'), KeyModifiers::empty())
        .unwrap();
    // Same as the loaded picker: a non-empty query is cleared first.
    let action = picker
        .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
        .unwrap();
    assert!(matches!(action, OverlayAction::Continue));
    assert!(picker.search_query.is_empty());
    assert!(
        picker.search_active,
        "search box keeps focus after clearing"
    );
    let action = picker
        .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
        .unwrap();
    assert!(matches!(action, OverlayAction::Close));
    let mut picker = SessionPicker::loading();
    picker.focus_search_input();
    picker
        .handle_overlay_key(KeyCode::Char('x'), KeyModifiers::empty())
        .unwrap();
    let action = picker
        .handle_overlay_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        matches!(action, OverlayAction::Close),
        "Ctrl+C always closes"
    );
}

#[test]
fn loading_search_keeps_word_delete_and_clear_shortcuts() {
    for (code, modifiers, expected) in [
        (KeyCode::Char('w'), KeyModifiers::CONTROL, "héllo "),
        (KeyCode::Backspace, KeyModifiers::CONTROL, "héllo "),
        (KeyCode::Char('\u{8}'), KeyModifiers::empty(), "héllo "),
        (KeyCode::Char('u'), KeyModifiers::CONTROL, ""),
    ] {
        let mut picker = SessionPicker::loading();
        picker.focus_search_input();
        picker.search_query = "héllo 世界 ".into();
        let action = picker.handle_overlay_key(code, modifiers).unwrap();
        assert!(matches!(action, OverlayAction::Continue));
        assert_eq!(picker.search_query, expected);
        assert!(picker.search_active);
        assert!(picker.loading_message.is_some());
        picker.reseed_grouped(
            Vec::new(),
            vec![make_session(
                "session_hello",
                "héllo world",
                false,
                SessionStatus::Closed,
            )],
        );
        assert_eq!(picker.search_query, expected);
        wait_for_picker_search(&mut picker);
        assert_eq!(visible_ids(&picker), vec!["session_hello"]);
    }
}

/// In the search box plain `s` is text, so the filter shortcut must still be
/// reachable: Ctrl+S cycles forward, Ctrl+Shift+S backward, the query stays
/// untouched, and the hints name the chord.
#[test]
fn test_search_ctrl_s_cycles_filter_without_typing() {
    let mut picker = type_to_search_picker();
    picker.focus_search_input();
    picker
        .handle_overlay_key(KeyCode::Char('o'), KeyModifiers::empty())
        .unwrap();
    let start = picker.filter_mode;

    picker
        .handle_overlay_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(picker.filter_mode, start.next(), "Ctrl+S cycles forward");
    assert_eq!(picker.search_query, "o", "Ctrl+S is not query text");
    assert!(picker.search_active, "Ctrl+S keeps the search box focused");

    // Terminals report Ctrl+Shift+S either as 'S' or as 's' with SHIFT.
    for (c, mods) in [
        ('S', KeyModifiers::CONTROL | KeyModifiers::SHIFT),
        ('s', KeyModifiers::CONTROL | KeyModifiers::SHIFT),
    ] {
        let before = picker.filter_mode;
        picker.handle_overlay_key(KeyCode::Char(c), mods).unwrap();
        assert_eq!(picker.filter_mode, before.previous(), "{c:?} cycles back");
    }
    assert_eq!(picker.search_query, "o");

    let text = rendered_text(&mut picker);
    assert!(text.contains("(Ctrl+S filter)"), "title names the chord");
    assert!(text.contains("Ctrl+S filter"), "footer names it");

    // Plain `s` is still text while searching.
    picker
        .handle_overlay_key(KeyCode::Char('s'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.search_query, "os");
}

/// `/resume` opens while the index still loads, so Ctrl+S must work then too
/// and the chosen filter must apply once the sessions arrive.
#[test]
fn test_loading_picker_ctrl_s_filter_survives_reseed() {
    let mut picker = SessionPicker::loading();
    picker.focus_search_input();
    let start = picker.filter_mode;
    // All -> cloud -> current dir -> catch up -> saved.
    for _ in 0..4 {
        picker
            .handle_overlay_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
            .unwrap();
    }
    assert_eq!(picker.filter_mode, start.next().next().next().next());
    assert_eq!(picker.filter_mode, SessionFilterMode::Saved);
    assert!(picker.search_query.is_empty(), "Ctrl+S is not query text");

    let mut saved = make_session("session_saved", "saved", false, SessionStatus::Closed);
    saved.saved = true;
    let other = make_session("session_other", "other", false, SessionStatus::Closed);
    picker.reseed_grouped(Vec::new(), vec![saved, other]);
    assert_eq!(picker.filter_mode, SessionFilterMode::Saved);
    assert_eq!(visible_ids(&picker), vec!["session_saved".to_string()]);
}

/// A filter picked with Ctrl+S while the index loads is the user's choice, so
/// the project-scope default applied after the load must not replace it.
#[test]
fn test_loading_picker_ctrl_s_choice_beats_project_scope_default() {
    let mut picker = SessionPicker::loading();
    picker.set_current_dir(Some("/work/project".to_string()));
    picker.focus_search_input();
    // Forward then back again: the user lands on All on purpose.
    for mods in [
        KeyModifiers::CONTROL,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ] {
        picker.handle_overlay_key(KeyCode::Char('s'), mods).unwrap();
    }
    assert_eq!(picker.filter_mode, SessionFilterMode::All);

    let mut here = make_session("session_here", "here", false, SessionStatus::Closed);
    here.working_dir = Some("/work/project".to_string());
    let other = make_session("session_other", "other", false, SessionStatus::Closed);
    picker.reseed_grouped(Vec::new(), vec![here, other]);
    picker.prefer_current_dir_filter();
    assert_eq!(picker.filter_mode, SessionFilterMode::All);
    assert_eq!(visible_ids(&picker).len(), 2);
}

#[test]
fn test_loading_list_typing_restarts_search_before_cached_and_fresh_updates() {
    for use_slash in [false, true] {
        let mut picker = SessionPicker::loading();
        picker.focus_search_input();
        picker
            .handle_overlay_key(KeyCode::Tab, KeyModifiers::empty())
            .unwrap();
        if use_slash {
            picker
                .handle_overlay_key(KeyCode::Char('/'), KeyModifiers::empty())
                .unwrap();
            assert!(picker.search_input_focused());
            assert!(picker.search_query.is_empty());
        }
        picker
            .handle_overlay_key(KeyCode::Char('x'), KeyModifiers::empty())
            .unwrap();
        assert!(picker.search_input_focused());
        assert_eq!(picker.search_query, "x");

        for fresh in [false, true] {
            let matching = make_session("session_x", "x", false, SessionStatus::Closed);
            let other = make_session("session_other", "other", false, SessionStatus::Closed);
            let sessions = (Vec::new(), vec![matching, other]);
            let update = if fresh {
                SessionListUpdate::Fresh(Ok(sessions))
            } else {
                SessionListUpdate::Cached(sessions)
            };
            picker.apply_session_list_update(update).unwrap();
            assert!(picker.search_input_focused());
            assert_eq!(picker.search_query, "x");
            wait_for_picker_search(&mut picker);
            assert_eq!(visible_ids(&picker), vec!["session_x".to_string()]);
        }
    }
}

#[test]
fn test_loading_tab_preserves_list_focus_through_cached_and_fresh_updates() {
    for query in ["", "quota"] {
        let mut picker = SessionPicker::loading();
        picker.focus_search_input();
        for c in query.chars() {
            picker
                .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
                .unwrap();
        }
        picker
            .handle_overlay_key(KeyCode::Tab, KeyModifiers::empty())
            .unwrap();
        assert!(!picker.search_input_focused());
        assert_eq!(picker.search_query, query);

        for fresh in [false, true] {
            let session = make_session("session_quota", "quota", false, SessionStatus::Closed);
            let sessions = (Vec::new(), vec![session]);
            let update = if fresh {
                SessionListUpdate::Fresh(Ok(sessions))
            } else {
                SessionListUpdate::Cached(sessions)
            };
            picker.apply_session_list_update(update).unwrap();
            assert!(!picker.search_input_focused());
            assert_eq!(picker.search_query, query);
            assert!(matches!(
                picker
                    .handle_overlay_key(KeyCode::Char('q'), KeyModifiers::empty())
                    .unwrap(),
                OverlayAction::Close
            ));
        }
    }
}

#[test]
fn test_search_query_and_filter_survive_cached_and_fresh_session_updates() {
    let mut picker = SessionPicker::loading();
    picker.focus_search_input();
    for _ in 0..4 {
        picker
            .handle_overlay_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
            .unwrap();
    }
    for c in "quota".chars() {
        picker
            .handle_overlay_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }

    for fresh in [false, true] {
        let mut saved = make_session("session_quota", "quota", false, SessionStatus::Closed);
        saved.saved = true;
        let other = make_session("session_other", "other", false, SessionStatus::Closed);
        let sessions = (Vec::new(), vec![saved, other]);
        let update = if fresh {
            SessionListUpdate::Fresh(Ok(sessions))
        } else {
            SessionListUpdate::Cached(sessions)
        };

        assert_eq!(picker.apply_session_list_update(update).unwrap(), fresh);
        assert!(picker.search_input_focused());
        assert_eq!(picker.search_query, "quota");
        assert_eq!(picker.filter_mode, SessionFilterMode::Saved);
        wait_for_picker_search(&mut picker);
        assert_eq!(visible_ids(&picker), vec!["session_quota".to_string()]);
    }
}
