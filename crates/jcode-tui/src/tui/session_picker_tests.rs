// Purpose: Build reusable session, transcript, search and terminal fixtures and register resume regression suites.
// Invariants: Keep synthetic identity and timestamps consistent and wait for progressive search before checking visible results.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
// ├── external: chrono [test]
// └── external: ratatui [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;
use chrono::{Duration as ChronoDuration, Utc};
use ratatui::layout::Position;
use std::io::Write;
use std::time::{Duration as StdDuration, SystemTime};

#[path = "session_picker_tests/resume_canvas.rs"]
mod resume_canvas;

fn write_session_file_with_mtime(
    path: impl AsRef<std::path::Path>,
    content: &str,
    modified_secs: u64,
) {
    let mut file = std::fs::File::create(path.as_ref()).expect("create session file");
    file.write_all(content.as_bytes())
        .expect("write session file");
    file.set_modified(SystemTime::UNIX_EPOCH + StdDuration::from_secs(modified_secs))
        .expect("set modified time");
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
}

pub(super) fn make_session_for_presence(id: &str) -> SessionInfo {
    make_session(id, id, false, SessionStatus::Closed)
}

fn make_session(id: &str, short_name: &str, is_debug: bool, status: SessionStatus) -> SessionInfo {
    make_session_with_flags(id, short_name, is_debug, false, status)
}

#[path = "session_picker_tests/identity_search.rs"]
mod identity_search;

fn make_session_with_flags(
    id: &str,
    short_name: &str,
    is_debug: bool,
    is_canary: bool,
    status: SessionStatus,
) -> SessionInfo {
    let now = Utc::now();
    let title = "Test session".to_string();
    let working_dir = Some("/tmp".to_string());
    let messages_preview = vec![
        PreviewMessage {
            role: "user".to_string(),
            content: "hello".to_string(),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        },
        PreviewMessage {
            role: "assistant".to_string(),
            content: "world".to_string(),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        },
    ];
    let search_index = build_search_index(
        id,
        short_name,
        &title,
        working_dir.as_deref(),
        None,
        &messages_preview,
    );

    SessionInfo {
        id: id.to_string(),
        parent_id: None,
        short_name: short_name.to_string(),
        icon: "🧪".to_string(),
        title,
        message_count: 2,
        user_message_count: 1,
        assistant_message_count: 1,
        created_at: now - ChronoDuration::minutes(5),
        last_message_time: now - ChronoDuration::minutes(1),
        last_active_at: Some(now - ChronoDuration::minutes(1)),
        working_dir,
        model: None,
        provider_key: None,
        is_canary,
        is_debug,
        saved: false,
        save_label: None,
        status,
        needs_catchup: false,
        estimated_tokens: 200,
        first_user_prompt: messages_preview
            .iter()
            .find(|msg| msg.role == "user" && !msg.content.trim().is_empty())
            .map(|msg| msg.content.clone()),
        messages_preview,
        search_index,
        server_name: None,
        server_icon: None,
        source: SessionSource::Jcode,
        resume_target: ResumeTarget::JcodeSession {
            session_id: id.to_string(),
        },
        external_path: None,
        user_intention: None,
        todo_statuses: Vec::new(),
    }
}

#[path = "session_picker_tests/loading_and_benchmarks.rs"]
mod loading_and_benchmarks;
fn wait_for_picker_search(picker: &mut SessionPicker) {
    picker.poll_transcript_search();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while picker.transcript_search.pending() {
        assert!(std::time::Instant::now() < deadline, "search timed out");
        picker.poll_transcript_search();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

include!("session_picker_tests/live_presence.rs");

fn make_claude_session(session_id: &str) -> SessionInfo {
    let mut session = make_session(
        &format!("claude:{session_id}"),
        "claude live",
        false,
        SessionStatus::Closed,
    );
    session.source = SessionSource::ClaudeCode;
    session.provider_key = Some("claude-code".to_string());
    session.resume_target = ResumeTarget::ClaudeCodeSession {
        session_id: session_id.to_string(),
        session_path: format!("/tmp/{session_id}.jsonl"),
    };
    session
}

/// Build a session with many short user/assistant turns so the preview overflows
/// a small viewport (used to exercise the preview scrollbar + sticky header).
fn make_session_with_many_turns(id: &str, turns: usize) -> SessionInfo {
    let mut session = make_session(id, id, false, SessionStatus::Closed);
    let mut preview = Vec::new();
    for i in 0..turns {
        preview.push(PreviewMessage {
            role: "user".to_string(),
            content: format!("user prompt number {i}"),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        });
        preview.push(PreviewMessage {
            role: "assistant".to_string(),
            content: format!("assistant reply number {i}"),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        });
    }
    session.first_user_prompt = preview.first().map(|m| m.content.clone());
    session.messages_preview = preview;
    session
}

fn picker_buffer(picker: &mut SessionPicker, w: u16, h: u16) -> ratatui::buffer::Buffer {
    let backend = ratatui::backend::TestBackend::new(w, h);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    terminal.backend().buffer().clone()
}

fn buffer_text(picker: &mut SessionPicker, w: u16, h: u16) -> String {
    let backend = ratatui::backend::TestBackend::new(w, h);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer().clone();
    buffer.content().iter().map(|cell| cell.symbol()).collect()
}

#[path = "session_picker_search_tests.rs"]
mod search;

#[test]
fn onboarding_start_label_marks_home_directory() {
    let Some(home) = jcode_env::home_dir() else {
        return;
    };
    let mut picker = SessionPicker::new(Vec::new());
    picker.set_current_dir(Some(home.display().to_string()));
    picker.activate_onboarding_banner(vec![Line::from("Welcome to jcode")]);
    let lines = onboarding::render_onboarding_picker_lines(&mut picker, 120, 40);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("New session in ~ (home)")),
        "home directory should read '~ (home)': {lines:#?}"
    );
}
#[path = "session_picker_scope_tests.rs"]
mod project_scope;

#[path = "session_picker_tests/onboarding.rs"]
mod onboarding;

#[path = "session_picker_tests_additional_tests.rs"]
mod additional_copy_session_identifier_reports_success_and_failure;

#[path = "session_picker_tests/inventory.rs"]
mod inventory;

#[path = "session_picker_tests/visibility.rs"]
mod visibility;

#[path = "session_picker_tests/ranking.rs"]
mod ranking;

#[path = "session_picker_tests/actions.rs"]
mod actions;

#[path = "session_picker_tests/benchmarks.rs"]
mod benchmarks;

#[path = "session_picker_tests/scrolling.rs"]
mod scrolling;

#[path = "session_picker_tests/refresh_keys.rs"]
mod refresh_keys;

#[path = "session_picker_tests/highlights.rs"]
mod highlights;
