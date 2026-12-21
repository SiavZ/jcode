// Purpose: Check cloud directory markers, current project styling, token highlights and preview jumps.
// Invariants: Match each token independently and default to the bottom of the transcript without a query.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn cloud_session_directory_uses_cloud_icon() {
    let mut session = make_session("cloud_repo", "cloud_repo", false, SessionStatus::Closed);
    session.working_dir = Some("/home/jeremy/justrust-clean-room".into());
    let picker = SessionPicker::new(vec![session.clone()]);
    let local_rows = picker.render_session_item_lines(&session, false);
    assert!(line_text(&local_rows[1]).contains("📁"));

    session.server_icon = Some("☁".into());
    session.server_name = Some("cloud: jcode-cloud".into());
    let cloud_rows = picker.render_session_item_lines(&session, false);
    let directory = line_text(&cloud_rows[1]);
    assert!(directory.contains("☁"));
    assert!(!directory.contains("📁"));
    assert!(directory.contains("justrust-clean-room"));
}

#[test]
fn test_current_dir_highlight_marks_matching_sessions() {
    let mut same = make_session("same_dir", "same", false, SessionStatus::Closed);
    same.working_dir = Some("/home/jeremy/project".to_string());
    let mut other = make_session("other_dir", "other", false, SessionStatus::Closed);
    other.working_dir = Some("/home/jeremy/elsewhere".to_string());

    let mut picker = SessionPicker::new(vec![same.clone(), other.clone()]);
    // Trailing slash on the current dir should still match (normalization).
    picker.set_current_dir(Some("/home/jeremy/project/".to_string()));

    assert!(picker.session_in_current_dir(&same));
    assert!(!picker.session_in_current_dir(&other));

    let rows = picker.render_session_item_lines(&same, false);
    let text: String = rows.iter().map(line_text).collect::<Vec<_>>().join("\n");
    assert!(
        text.contains("here"),
        "matching session should show the `here` marker: {text}"
    );

    // The marker and directory line should be styled with the same-dir accent
    // green so the highlight is visually distinct, not just present as text.
    let same_dir_color = rgb(120, 200, 140);
    let marker_styled_green = rows.iter().any(|line| {
        line.spans
            .iter()
            .any(|span| span.content.contains("here") && span.style.fg == Some(same_dir_color))
    });
    assert!(
        marker_styled_green,
        "`here` marker should be rendered in the same-dir accent color"
    );

    let other_rows = picker.render_session_item_lines(&other, false);
    let other_text: String = other_rows
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !other_text.contains("▸ here"),
        "non-matching session should not show the marker: {other_text}"
    );
}

#[test]
fn test_current_dir_highlight_absent_without_current_dir() {
    let mut session = make_session("s", "s", false, SessionStatus::Closed);
    session.working_dir = Some("/home/jeremy/project".to_string());
    let picker = SessionPicker::new(vec![session.clone()]);
    // No current_dir set: nothing is highlighted.
    assert!(!picker.session_in_current_dir(&session));
}

#[test]
fn highlight_spans_marks_query_occurrences() {
    let base = Style::default().fg(Color::White);
    let tokens = vec!["resume".to_string()];
    let spans = SessionPicker::highlight_spans("Fix the Resume bug", &tokens, base);
    let combined: String = spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(combined, "Fix the Resume bug");

    let highlighted: Vec<&str> = spans
        .iter()
        .filter(|s| s.style.add_modifier.contains(Modifier::BOLD))
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        highlighted,
        vec!["Resume"],
        "match should be highlighted case-insensitively"
    );
}

#[test]
fn highlight_spans_marks_each_token_independently() {
    // Multi-word queries highlight every token (order independent), matching the
    // AND-token filter semantics.
    let base = Style::default().fg(Color::White);
    let tokens = vec!["resume".to_string(), "bug".to_string()];
    let spans = SessionPicker::highlight_spans("Fix the Resume bug now", &tokens, base);
    let combined: String = spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(combined, "Fix the Resume bug now");
    let highlighted: Vec<&str> = spans
        .iter()
        .filter(|s| s.style.add_modifier.contains(Modifier::BOLD))
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        highlighted,
        vec!["Resume", "bug"],
        "every token should be highlighted"
    );
}

#[test]
fn highlight_spans_without_query_returns_single_span() {
    let base = Style::default().fg(Color::White);
    let spans = SessionPicker::highlight_spans("hello world", &[], base);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].content.as_ref(), "hello world");
}

#[test]
fn search_highlights_matching_title_in_rendered_rows() {
    let session = make_session("abc", "deploy pipeline", false, SessionStatus::Closed);
    let mut picker = SessionPicker::new(vec![session]);
    // make_session sets title = "Test session"; search a substring of the title.
    picker.search_query = "sess".to_string();
    let rows = picker.render_session_item_lines(picker.all_sessions.first().unwrap(), false);
    let has_highlight = rows[0]
        .spans
        .iter()
        .any(|s| s.content.as_ref() == "sess" && s.style.add_modifier.contains(Modifier::BOLD));
    assert!(
        has_highlight,
        "query substring in title should be highlighted"
    );
}

#[test]
fn search_highlights_match_in_preview_and_scrolls_to_it() {
    // A long transcript where a distinctive term ("flibbertigibbet") appears only
    // in an early message. Searching for it should both highlight the match in the
    // preview pane and scroll the preview to the match rather than to the bottom.
    let mut session = make_session_with_many_turns("long", 60);
    // Inject the unique term near the top of the transcript.
    session.messages_preview[4].content = "the magic flibbertigibbet token".to_string();
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;

    let w = 100u16;
    let h = 16u16;

    // Baseline: no search -> auto-scrolls to bottom.
    let _ = buffer_text(&mut picker, w, h);
    let bottom_scroll = picker.scroll_offset;
    assert!(
        bottom_scroll > 0,
        "long preview should scroll to bottom by default"
    );

    // Now search for the unique early term. Reset auto-scroll like a keystroke would.
    picker.search_query = "flibbertigibbet".to_string();
    picker.auto_scroll_preview = true;
    let text = buffer_text(&mut picker, w, h);

    // The preview should have scrolled to the match (near the top), not the bottom.
    assert!(
        picker.scroll_offset < bottom_scroll,
        "preview should scroll up to the match (got {}, bottom was {})",
        picker.scroll_offset,
        bottom_scroll
    );
    assert!(
        text.contains("flibbertigibbet"),
        "matched term should be visible in the preview after scrolling"
    );

    // The match should be highlighted (bold) where the renderer drew it.
    let buffer = picker_buffer(&mut picker, w, h);
    let highlighted = (0..h).any(|y| {
        let row: String = (0..w).map(|x| buffer[(x, y)].symbol()).collect();
        row.find("flibbertigibbet").is_some_and(|byte| {
            let x = row[..byte].chars().count() as u16;
            buffer[(x, y)].modifier.contains(Modifier::BOLD)
        })
    });
    assert!(
        highlighted,
        "matched term in preview body should be highlighted"
    );
}

#[test]
fn preview_search_jumps_to_user_prompt_before_earlier_tool_or_reply_text() {
    // Earlier assistant text mentions the word first, but the user's own
    // prompt later in the transcript is where the search must land.
    let mut session = make_session_with_many_turns("prompt_first", 60);
    session.messages_preview[1].content = "assistant mentions zorblax early".to_string();
    let prompt_idx = session
        .messages_preview
        .iter()
        .rposition(|msg| msg.role == "user")
        .unwrap();
    session.messages_preview[prompt_idx].content = "please zorblax the router".to_string();
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;
    picker.search_query = "zorblax".to_string();
    picker.auto_scroll_preview = true;
    let text = buffer_text(&mut picker, 100, 16);
    assert!(
        text.contains("please zorblax the router"),
        "preview should show the user's prompt, got: {text}"
    );
}

#[test]
fn search_hint_prefers_user_prompt_over_generated_intent() {
    let mut session = make_session("hint", "hint", false, SessionStatus::Closed);
    session.user_intention = Some("Generated routing summary".to_string());
    session.first_user_prompt = Some("fix the routing bug".to_string());
    let mut picker = SessionPicker::new(vec![session.clone()]);
    picker.search_query = "routing".to_string();
    let rows = picker.render_session_item_lines(&session, false);
    let text: String = rows.iter().map(line_text).collect::<Vec<_>>().join("\n");
    assert!(text.contains("prompt: fix the routing bug"), "{text}");
    assert!(!text.contains("intent:"), "{text}");
}

#[test]
fn preview_without_search_has_no_highlight_and_scrolls_to_bottom() {
    let session = make_session_with_many_turns("nosrch", 60);
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;
    let _ = buffer_text(&mut picker, 100, 16);
    assert!(
        picker.scroll_offset > 0,
        "should scroll to bottom without search"
    );
    let any_highlight = picker
        .preview_cache
        .as_ref()
        .expect("preview cache built")
        .wrapped_lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .any(|s| {
            s.style.add_modifier.contains(Modifier::BOLD) && s.style.fg == Some(rgb(255, 214, 90))
        });
    assert!(
        !any_highlight,
        "no search means no highlight color in preview"
    );
}
