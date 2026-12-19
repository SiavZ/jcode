// Purpose: Test cached project scope and the visible query, cursor and shortcut hints in search-first mode.
// Invariants: Restore isolated settings and keep the query tail visible by grapheme and terminal width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: tempfile [test]
// ├── external: unicode-segmentation [test]
// └── external: unicode-width [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
//! Tests for the search-first `/resume` picker: always-visible search box,
//! type-to-search, Tab to the list shortcuts, Esc clear/close.

use super::*;
use chrono::{Duration as ChronoDuration, Utc};

#[path = "session_picker_selection_intent_tests.rs"]
mod selection_intent;

struct ProjectScopeRefreshEnv {
    home: Option<std::ffi::OsString>,
    scope: Option<std::ffi::OsString>,
    temp: tempfile::TempDir,
}

impl ProjectScopeRefreshEnv {
    fn new(enabled: bool) -> Self {
        let temp = tempfile::tempdir().expect("test home");
        let guard = Self {
            home: jcode_env::var_os("JCODE_HOME"),
            scope: jcode_env::var_os("JCODE_RESUME_PROJECT_SCOPE"),
            temp,
        };
        crate::env::set_var("JCODE_HOME", guard.temp.path());
        crate::env::set_var("JCODE_RESUME_PROJECT_SCOPE", enabled.to_string());
        crate::config::Config::invalidate_cache();
        guard
    }
}

impl Drop for ProjectScopeRefreshEnv {
    fn drop(&mut self) {
        for (name, previous) in [
            ("JCODE_HOME", &self.home),
            ("JCODE_RESUME_PROJECT_SCOPE", &self.scope),
        ] {
            match previous {
                Some(value) => crate::env::set_var(name, value),
                None => crate::env::remove_var(name),
            }
        }
        crate::config::Config::invalidate_cache();
    }
}

fn project_scope_session(id: &str, dir: &str, minutes_ago: i64) -> SessionInfo {
    let mut session = make_session(id, id, false, SessionStatus::Closed);
    session.title = id.to_string();
    session.working_dir = Some(dir.to_string());
    session.last_message_time = Utc::now() - ChronoDuration::minutes(minutes_ago);
    session
}

fn assert_cached_project_scope_highlight_survives(enabled: bool) {
    let _lock = crate::storage::lock_test_env();
    let _env = ProjectScopeRefreshEnv::new(enabled);
    let first = project_scope_session("outside_first", "/work/elsewhere", 1);
    let chosen = project_scope_session("outside_chosen", "/work/elsewhere", 2);
    let here = project_scope_session("fresh_project", "/work/project", 0);
    let mut picker = SessionPicker::loading();
    picker.set_current_dir(Some("/work/project".to_string()));
    picker.focus_search_input();
    picker
        .apply_session_list_update(SessionListUpdate::Cached((
            Vec::new(),
            vec![first.clone(), chosen.clone()],
        )))
        .unwrap();
    assert_eq!(picker.filter_mode, SessionFilterMode::All);
    picker
        .handle_overlay_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.selected_session().unwrap().id, "outside_chosen");
    assert!(!picker.filter_mode_user_chosen);

    picker
        .apply_session_list_update(SessionListUpdate::Fresh(Ok((
            Vec::new(),
            vec![here, chosen, first],
        ))))
        .unwrap();
    assert_eq!(picker.filter_mode, SessionFilterMode::All);
    assert_eq!(picker.selected_session().unwrap().id, "outside_chosen");
    let action = picker
        .handle_overlay_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert!(matches!(
        action,
        OverlayAction::Selected(
            PickerResult::SelectedInCurrentTerminal(targets)
                | PickerResult::SelectedInNewTerminal(targets)
        ) if matches!(targets.as_slice(), [ResumeTarget::JcodeSession { session_id }]
                if session_id == "outside_chosen")
    ));
}

#[test]
fn test_project_scope_refresh_keeps_cached_highlight_when_enabled() {
    assert_cached_project_scope_highlight_survives(true);
}

#[test]
fn test_project_scope_refresh_keeps_cached_highlight_when_disabled() {
    assert_cached_project_scope_highlight_survives(false);
}

#[test]
fn test_project_scope_refresh_scopes_first_nonempty_result_after_empty_cache() {
    // Arrows over an empty list choose nothing, so they keep the project default.
    for key in [None, Some(KeyCode::Up), Some(KeyCode::Down)] {
        let _lock = crate::storage::lock_test_env();
        let _env = ProjectScopeRefreshEnv::new(true);
        let mut picker = SessionPicker::loading();
        picker.set_current_dir(Some("/work/project".to_string()));
        picker.focus_search_input();
        if let Some(key) = key {
            picker.handle_overlay_key(key, KeyModifiers::NONE).unwrap();
        }
        picker
            .apply_session_list_update(SessionListUpdate::Cached((Vec::new(), Vec::new())))
            .unwrap();
        assert!(picker.selected_session().is_none());
        if let Some(key) = key {
            picker.handle_overlay_key(key, KeyModifiers::NONE).unwrap();
        }
        assert!(!picker.user_selection_intent, "{key:?}");
        picker
            .apply_session_list_update(SessionListUpdate::Fresh(Ok((
                Vec::new(),
                vec![
                    project_scope_session("outside", "/work/elsewhere", 0),
                    project_scope_session("here", "/work/project", 1),
                ],
            ))))
            .unwrap();
        assert_eq!(picker.filter_mode, SessionFilterMode::CurrentDir, "{key:?}");
        assert_eq!(visible_ids(&picker), vec!["here".to_string()]);
    }
}

#[test]
fn test_project_scope_refresh_preserves_explicit_all_choice_after_empty_cache() {
    let _lock = crate::storage::lock_test_env();
    let _env = ProjectScopeRefreshEnv::new(true);
    let mut picker = SessionPicker::loading();
    picker.set_current_dir(Some("/work/project".to_string()));
    picker.focus_search_input();
    for modifiers in [
        KeyModifiers::CONTROL,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ] {
        picker
            .handle_overlay_key(KeyCode::Char('s'), modifiers)
            .unwrap();
    }
    picker
        .apply_session_list_update(SessionListUpdate::Cached((Vec::new(), Vec::new())))
        .unwrap();
    picker
        .apply_session_list_update(SessionListUpdate::Fresh(Ok((
            Vec::new(),
            vec![
                project_scope_session("outside", "/work/elsewhere", 0),
                project_scope_session("here", "/work/project", 1),
            ],
        ))))
        .unwrap();
    assert!(picker.filter_mode_user_chosen);
    assert_eq!(picker.filter_mode, SessionFilterMode::All);
    assert_eq!(visible_ids(&picker).len(), 2);
}

fn type_to_search_picker() -> SessionPicker {
    let mut zebra = make_session("session_zebra", "zebra", false, SessionStatus::Closed);
    let mut otter = make_session("session_otter", "otter", false, SessionStatus::Closed);
    let mut build = make_session("session_build7", "build7", false, SessionStatus::Closed);
    zebra.last_message_time = Utc::now();
    otter.last_message_time = Utc::now() - ChronoDuration::minutes(1);
    build.last_message_time = Utc::now() - ChronoDuration::minutes(2);
    SessionPicker::new(vec![zebra, otter, build])
}

fn visible_ids(picker: &SessionPicker) -> Vec<String> {
    picker
        .visible_sessions
        .iter()
        .filter_map(|r| picker.session_by_ref(*r).map(|s| s.id.clone()))
        .collect()
}

#[test]
fn test_search_bar_always_rendered_with_placeholder() {
    let mut picker = type_to_search_picker();
    let backend = ratatui::backend::TestBackend::new(120, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer();
    let first_row: String = (0..buffer.area.width)
        .map(|x| {
            buffer[(x, picker.reserved_panel_area.unwrap().y)]
                .symbol()
                .to_string()
        })
        .collect();
    assert!(
        first_row.contains("Search sessions"),
        "list-mode placeholder should render on the first row: {first_row:?}"
    );

    picker.focus_search_input();
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer();
    let first_row: String = (0..buffer.area.width)
        .map(|x| {
            buffer[(x, picker.reserved_panel_area.unwrap().y)]
                .symbol()
                .to_string()
        })
        .collect();
    assert!(
        first_row.contains("🔍") && first_row.contains("▎"),
        "focused placeholder should render on the first row: {first_row:?}"
    );

    picker
        .handle_overlay_key(KeyCode::Char('z'), KeyModifiers::empty())
        .unwrap();
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer();
    let first_row: String = (0..buffer.area.width)
        .map(|x| {
            buffer[(x, picker.reserved_panel_area.unwrap().y)]
                .symbol()
                .to_string()
        })
        .collect();
    assert!(
        first_row.contains('z'),
        "query should render: {first_row:?}"
    );
    assert!(!first_row.contains("Type to search sessions"));
}

fn rendered_text(picker: &mut SessionPicker) -> String {
    let backend = ratatui::backend::TestBackend::new(200, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .flat_map(|y| (0..buffer.area.width).map(move |x| (x, y)))
        .map(|(x, y)| buffer[(x, y)].symbol().to_string())
        .collect()
}

#[test]
fn test_search_live_claude_t_is_text_and_hint_points_at_tab() {
    let session = make_claude_session("claude-search-id");
    let mut picker = SessionPicker::new(vec![session]);
    picker.set_live_presence_for_test(vec![live_presence("claude:claude-search-id", false)]);
    picker.focus_search_input();

    assert!(
        rendered_text(&mut picker).contains("Tab, T take over live Claude"),
        "search mode keeps the takeover hint, pointing at Tab first"
    );

    picker
        .handle_overlay_key(KeyCode::Char('T'), KeyModifiers::empty())
        .unwrap();
    assert!(!picker.claude_takeover_confirmation_active_for_test());
    assert_eq!(
        picker.search_query, "T",
        "T is query text in the search box"
    );

    picker
        .handle_overlay_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();
    picker
        .handle_overlay_key(KeyCode::Tab, KeyModifiers::empty())
        .unwrap();
    assert!(rendered_text(&mut picker).contains(" T take over live Claude"));
    picker
        .handle_overlay_key(KeyCode::Char('T'), KeyModifiers::empty())
        .unwrap();
    assert!(
        picker.claude_takeover_confirmation_active_for_test(),
        "after Tab, T starts the explicit takeover confirmation"
    );
}

#[test]
fn long_search_row_keeps_cursor_and_query_tail_visible_by_display_cells() {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    for query in [
        format!("{}tailZ", "long search ".repeat(12)),
        format!("{}e\u{301}👩‍💻", "界".repeat(60)),
        format!("{}界", "界".repeat(60)),
        format!("{}e\u{301}", "界".repeat(60)),
    ] {
        let tail = query.graphemes(true).next_back().unwrap();
        let mut picker = type_to_search_picker();
        picker.search_query = query.clone();
        picker.focus_search_input();
        for width in 1..=32 {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width + 2, 3)).unwrap();
            terminal
                .draw(|frame| {
                    picker.render_search_bar(frame, ratatui::layout::Rect::new(1, 1, width, 1));
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let row: String = (1..=width).map(|x| buffer[(x, 1)].symbol()).collect();
            assert!(row.contains('▎'), "cursor hidden at width {width}: {row:?}");
            // The cursor takes one cell; the newest grapheme gets the rest
            // before the ellipsis does.
            if usize::from(width) > tail.width() {
                assert!(
                    row.contains(tail),
                    "newest text hidden at width {width}: {row:?}"
                );
                if usize::from(width) > tail.width() + 1 {
                    assert!(
                        row.contains('…'),
                        "missing truncation at width {width}: {row:?}"
                    );
                }
            }
            for x in 0..width + 2 {
                assert_eq!(buffer[(x, 0)].symbol(), " ");
                assert_eq!(buffer[(x, 2)].symbol(), " ");
            }
            assert_eq!(buffer[(0, 1)].symbol(), " ");
            assert_eq!(buffer[(width + 1, 1)].symbol(), " ");
        }
    }
}

#[path = "session_picker_tests/search_keys.rs"]
mod search_keys;

#[path = "session_picker_tests/search_refresh.rs"]
mod search_refresh;
