// Purpose: Classify navigation keys, toggle the commit log and render command matches during selection.
// Invariants: Follow the selected row through scrolling and accept the highlighted suggestion locally and remotely.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_is_scroll_only_key_detects_navigation_inputs() {
    let mut app = create_test_app();

    let (up_code, up_mods) = scroll_up_key(&app);
    assert!(super::super::input::is_scroll_only_key(
        &app, up_code, up_mods
    ));

    let (down_code, down_mods) = scroll_down_key(&app);
    assert!(super::super::input::is_scroll_only_key(
        &app, down_code, down_mods
    ));

    app.diff_pane_focus = true;
    assert!(super::super::input::is_scroll_only_key(
        &app,
        KeyCode::Char('j'),
        KeyModifiers::empty()
    ));

    // Alt+G opens the commit log overlay, which needs a full redraw.
    assert!(!super::super::input::is_scroll_only_key(
        &app,
        KeyCode::Char('g'),
        KeyModifiers::ALT
    ));

    assert!(!super::super::input::is_scroll_only_key(
        &app,
        KeyCode::Char('a'),
        KeyModifiers::empty()
    ));
    assert!(!super::super::input::is_scroll_only_key(
        &app,
        KeyCode::Enter,
        KeyModifiers::empty()
    ));
}

#[test]
fn test_alt_g_opens_and_closes_commit_log_overlay() {
    let mut app = create_test_app();
    // Build a throwaway repo with several commits. CI checks out with
    // `fetch-depth: 1`, so the jcode checkout itself has a single commit and
    // scrolling down one row would clamp back to 0.
    let repo = tempfile::tempdir().expect("tempdir");
    let git = |args: &[&str]| {
        let status = jcode_env::command("git")
            .current_dir(repo.path())
            .args([
                "-c",
                "user.name=jcode test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    for n in 0..3 {
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("commit {n}"),
        ]);
    }
    app.session.working_dir = Some(repo.path().to_string_lossy().to_string());
    let diff_mode_before = app.diff_mode;

    assert!(super::super::input::handle_navigation_shortcuts(
        &mut app,
        KeyCode::Char('g'),
        KeyModifiers::ALT
    ));
    assert_eq!(
        app.diff_mode, diff_mode_before,
        "Alt+G no longer cycles diffs"
    );
    let overlay = app.commit_log_overlay.as_ref().expect("overlay opens");
    assert!(overlay.error.is_none(), "{:?}", overlay.error);
    assert!(!overlay.entries.is_empty());

    app.handle_commit_log_key(KeyCode::Char('j')).unwrap();
    assert_eq!(app.commit_log_overlay.as_ref().unwrap().scroll, 1);
    app.handle_commit_log_key(KeyCode::Esc).unwrap();
    assert!(app.commit_log_overlay.is_none());
}

#[test]
fn test_fuzzy_command_suggestions() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/mdl");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/model"));
}

#[test]
fn test_swarm_effort_autocomplete_and_help() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("openai".into());
    app.remote_provider_model = Some("gpt-6.3-astra".into());
    for invalid in ["/effort minimal", "/effort none"] {
        assert!(
            !app.get_suggestions_for(invalid)
                .iter()
                .any(|(cmd, _)| cmd == invalid)
        );
    }
    assert!(
        app.get_suggestions_for("/effort persistent")
            .iter()
            .any(|(cmd, _)| cmd == "/effort persistent")
    );
    let suggestions = app.get_suggestions_for("/effort swarm");
    let (_, label) = suggestions
        .iter()
        .find(|(cmd, _)| cmd == "/effort swarm")
        .expect("swarm mode should be suggested");
    assert_eq!(*label, super::super::effort_display_label("swarm"));
    assert!(label.contains("[Beta]"));
    assert!(
        !suggestions
            .iter()
            .any(|(cmd, _)| cmd == "/effort swarm-deep")
    );
    let help = app.command_help("effort").expect("effort help");
    assert!(help.contains("swarm_root_effort"));
    assert!(!help.contains("swarm_deep_root_effort"));
    assert!(help.contains("Use swarms to get things done in parallel."));
    assert!(!help.contains("run at max reasoning"));
}

#[test]
fn test_refresh_model_list_command_suggestions() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/refresh");
    assert!(
        suggestions
            .iter()
            .any(|(cmd, _)| cmd == "/refresh-model-list")
    );
    assert!(!suggestions.iter().any(|(cmd, _)| cmd == "/refresh-models"));

    let spaced = app.get_suggestions_for("/refresh ");
    assert!(spaced.is_empty());
}

#[test]
fn test_command_suggestion_arrow_and_ctrl_navigation_accepts_highlighted_row() {
    let mut app = create_test_app();
    app.input = "/con".to_string();
    app.cursor_pos = app.input.len();
    let suggestions = app.command_suggestions();
    assert!(suggestions.len() >= 2);

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 1);
    app.handle_key(KeyCode::Char('k'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 0);
    app.handle_key(KeyCode::Char('j'), KeyModifiers::CONTROL)
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 1);

    let expected = suggestions[1].0.clone();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input, expected);
    assert_eq!(app.cursor_pos, app.input.len());
}

#[test]
fn test_command_suggestion_navigation_moves_through_all_rows_and_allows_shift_arrow_noise() {
    let mut app = create_test_app();
    app.input = "/".to_string();
    app.cursor_pos = app.input.len();
    let suggestion_count = app.command_suggestions().len();
    assert!(suggestion_count > crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT);

    for expected in 1..=crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT {
        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
        assert_eq!(app.command_suggestion_selected, expected);
    }

    app.handle_key(KeyCode::Down, KeyModifiers::SHIFT).unwrap();
    assert_eq!(
        app.command_suggestion_selected,
        crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT + 1
    );
    app.handle_key(KeyCode::Up, KeyModifiers::SHIFT).unwrap();
    assert_eq!(
        app.command_suggestion_selected,
        crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT
    );

    for _ in 0..suggestion_count {
        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
    }
    assert_eq!(
        app.command_suggestion_selected,
        crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT
    );
}

fn command_cell_fg(
    terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
    command: &str,
) -> Option<ratatui::style::Color> {
    command_cell_at(terminal, command, 0).map(|cell| cell.fg)
}

/// Find the rendered suggestion row for `command` in the terminal buffer and
/// return the cell at `offset` characters into the command (0 is the leading
/// '/'). Suggestion rows render as `{command}  {description}`, which
/// distinguishes them from the echoed input line that can also contain the
/// typed command text.
fn command_cell_at(
    terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
    command: &str,
    offset: u16,
) -> Option<ratatui::buffer::Cell> {
    let buf = terminal.backend().buffer();
    for y in 0..buf.area.height {
        let mut line = String::new();
        for x in 0..buf.area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        if let Some(x) = line.find(command) {
            let after = &line[x + command.len()..];
            let is_suggestion_row = after
                .strip_prefix("  ")
                .is_some_and(|desc| desc.starts_with(|c: char| !c.is_whitespace()));
            if is_suggestion_row {
                return Some(buf[(x as u16 + offset, y)].clone());
            }
        }
    }
    None
}

/// Expected fg for characters of a suggestion command that the fuzzy matcher
/// did NOT align with the typed query (dimmed toward black).
fn unmatched_command_fg(base: ratatui::style::Color) -> ratatui::style::Color {
    crate::tui::ui::input_ui::dim_command_color(Some(base))
}

/// Expected fg for characters of a suggestion command that the fuzzy matcher
/// aligned with the typed query (brightened toward white, rendered bold).
fn matched_command_fg(base: ratatui::style::Color) -> ratatui::style::Color {
    crate::tui::ui::input_ui::brighten_command_color(Some(base))
}

/// Assert the fuzzy-match recoloring of one rendered suggestion command:
/// the leading '/' is never part of the highlight, so it must be dimmed,
/// while the first command character (matched by the query) must be the
/// brightened base color and bold.
#[track_caller]
fn assert_command_match_recolored(
    terminal: &ratatui::Terminal<ratatui::backend::TestBackend>,
    command: &str,
    base: ratatui::style::Color,
) {
    let slash = command_cell_at(terminal, command, 0).expect("command not rendered");
    assert_eq!(
        slash.fg,
        unmatched_command_fg(base),
        "leading '/' of {command} should be dimmed base color"
    );
    let matched = command_cell_at(terminal, command, 1).expect("command not rendered");
    assert_eq!(
        matched.fg,
        matched_command_fg(base),
        "matched char of {command} should be brightened base color"
    );
    assert!(
        matched
            .style()
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD),
        "matched char of {command} should be bold"
    );
}

#[test]
fn test_command_suggestion_render_highlights_selected_row_by_color() {
    let _lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.input = "/con".to_string();
    app.cursor_pos = app.input.len();
    let suggestions = app.command_suggestions();
    assert!(suggestions.len() >= 2);
    let first = suggestions[0].0.clone();
    let second = suggestions[1].0.clone();

    let selected_base = crate::tui::color_support::rgb(255, 213, 128);
    let unselected_base = crate::tui::color_support::rgb(128, 203, 196);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 20))
        .expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);
    assert_command_match_recolored(&terminal, &first, selected_base);
    assert_command_match_recolored(&terminal, &second, unselected_base);

    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    render_and_snap(&app, &mut terminal);
    assert_command_match_recolored(&terminal, &first, unselected_base);
    assert_command_match_recolored(&terminal, &second, selected_base);
}

#[test]
fn test_single_command_suggestion_uses_selected_color_only() {
    let _lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.input = "/review".to_string();
    app.cursor_pos = app.input.len();
    let suggestions = app.command_suggestions();
    assert_eq!(suggestions.len(), 1);
    let command = suggestions[0].0.clone();

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 20))
        .expect("failed to create test terminal");
    render_and_snap(&app, &mut terminal);
    // A single suggestion still uses the selected-row base color; the fuzzy
    // match recoloring dims the '/' and brightens matched characters of it.
    assert_command_match_recolored(
        &terminal,
        &command,
        crate::tui::color_support::rgb(255, 213, 128),
    );
}

#[test]
fn test_command_suggestion_render_window_scrolls_with_selection() {
    let _lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.input = "/".to_string();
    app.cursor_pos = app.input.len();
    let suggestions = app.command_suggestions();
    let limit = crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT;
    assert!(suggestions.len() > limit);
    let first = suggestions[0].0.clone();
    let selected_after_scroll = suggestions[limit].0.clone();

    for _ in 0..limit {
        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
    }

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24))
        .expect("failed to create test terminal");
    let rendered = render_and_snap(&app, &mut terminal);
    assert!(
        !rendered.contains(&first),
        "the first suggestion should scroll out of the visible window:\n{rendered}"
    );
    assert!(
        rendered.contains(&selected_after_scroll),
        "the newly selected suggestion should be visible:\n{rendered}"
    );
    assert!(
        rendered.contains("↑"),
        "the scrolled window should indicate suggestions above:\n{rendered}"
    );
    assert_eq!(
        command_cell_fg(&terminal, &selected_after_scroll),
        Some(crate::tui::color_support::rgb(255, 213, 128))
    );
}

#[test]
fn test_remote_command_suggestion_arrow_and_ctrl_navigation_accepts_highlighted_row() {
    let mut app = create_test_app();
    app.input = "/con".to_string();
    app.cursor_pos = app.input.len();
    let suggestions = app.command_suggestions();
    assert!(suggestions.len() >= 2);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    rt.block_on(app.handle_remote_key(KeyCode::Down, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 1);
    rt.block_on(app.handle_remote_key(KeyCode::Char('k'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 0);
    rt.block_on(app.handle_remote_key(KeyCode::Char('j'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert_eq!(app.command_suggestion_selected, 1);

    let expected = suggestions[1].0.clone();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.input, expected);
    assert_eq!(app.cursor_pos, app.input.len());
}
