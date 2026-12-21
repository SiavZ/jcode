// Purpose: Check live batch row width, padding, progress and placement after committed assistant text.
// Invariants: Hold the render lock across changelog overrides and keep the shared swarm fixture available to sibling tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/prepare.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/dynamic_body.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/batch_tools.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/frame_layout.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/reasoning_history.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/swarm.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/thinking.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare_additional_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare_error_tests.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[path = "dynamic_body.rs"]
mod dynamic_body;

fn chat_swarm_member(session_id: &str) -> crate::protocol::SwarmMemberStatus {
    crate::protocol::SwarmMemberStatus {
        session_id: session_id.to_string(),
        friendly_name: Some("cow".to_string()),
        status: "running".to_string(),
        detail: None,
        task_label: Some("API reviewer".to_string()),
        role: Some("agent".to_string()),
        is_headless: Some(true),
        live_attachments: None,
        status_age_secs: Some(0),
        output_tail: None,
        report_back_to_session_id: Some("coordinator".to_string()),
        todo_progress: Some((1, 3)),
        todo_items: vec![
            crate::protocol::SwarmTodoItem {
                content: "Inspect authentication middleware".to_string(),
                status: "completed".to_string(),
                tool_intents: Vec::new(),
            },
            crate::protocol::SwarmTodoItem {
                content: "Test token refresh flow".to_string(),
                status: "in_progress".to_string(),
                tool_intents: vec![crate::protocol::SwarmToolIntent {
                    tool_call_id: "call-tests".to_string(),
                    tool_name: "bash".to_string(),
                    intent: "Run targeted authentication tests".to_string(),
                    status: "running".to_string(),
                    progress: Some(crate::protocol::SwarmToolProgress {
                        current: 27,
                        total: 43,
                        unit: Some("tests".to_string()),
                    }),
                }],
            },
            crate::protocol::SwarmTodoItem {
                content: "Report findings".to_string(),
                status: "pending".to_string(),
                tool_intents: Vec::new(),
            },
        ],
        runtime: crate::protocol::SwarmMemberRuntime {
            model: Some("openai:gpt-5.6-sol".to_string()),
            provider: Some("OpenAI".to_string()),
            auth_method: Some("OAuth".to_string()),
            effort: Some("high".to_string()),
            elapsed_secs: Some(18),
            activity_age_secs: None,
            ..Default::default()
        },
    }
}

// Changelog subjects and transcript text can mention the tool or path too.
fn live_batch_lines(frame: &PreparedChatFrame) -> Vec<&Line<'static>> {
    frame
        .sections
        .iter()
        .filter(|section| section.kind == PreparedSectionKind::BatchProgress)
        .flat_map(|section| &section.prepared.wrapped_lines)
        .filter(|line| !extract_line_text(line).trim().is_empty())
        .collect()
}

#[test]
fn test_prepare_messages_live_batch_rows_do_not_soft_wrap_on_narrow_width() {
    // Embedded update subjects can contain "batch" or "bash" too. This test
    // only measures the live batch rows, not the independently rendered box.
    let _lock = viewport_snapshot_test_lock();
    let _fixture = header::scoped_unseen_changelog_entries_override_for_tests(Vec::new());
    let state = TestState {
        display_messages: vec![DisplayMessage::user("build it")],
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(crate::bus::BatchProgress {
            session_id: "s".to_string(),
            tool_call_id: "tc".to_string(),
            total: 1,
            completed: 0,
            last_completed: None,
            running: vec![ToolCall {
                id: "batch-1-bash".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({
                    "command": "cargo test --package jcode --lib tui::ui::tests::render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width -- --nocapture"
                }),
                intent: None,
                thought_signature: None,
            }],
            subcalls: vec![crate::bus::BatchSubcallProgress {
                index: 1,
                tool_call: ToolCall {
                    id: "batch-1-bash".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({
                        "command": "cargo test --package jcode --lib tui::ui::tests::render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width -- --nocapture"
                    }),
                    intent: None,
                    thought_signature: None,
                },
                state: crate::bus::BatchSubcallState::Running,
            }],
        }),
        ..Default::default()
    };

    let prepared = prepare::prepare_messages(&state, 34, 20);
    let rendered: Vec<String> = live_batch_lines(&prepared)
        .into_iter()
        .map(extract_line_text)
        .collect();

    assert_eq!(rendered.len(), 2, "rendered={rendered:?}");
    assert!(rendered[0].contains("batch · 0/1 done"), "{rendered:?}");
    assert!(rendered[1].contains("bash $ cargo"), "{rendered:?}");
    assert!(rendered[1].contains('…'), "{rendered:?}");
    assert!(
        rendered.iter().all(|line| line.width() <= 33),
        "{rendered:?}"
    );
}

#[test]
fn test_prepare_messages_centered_live_batch_rows_keep_dedicated_padding_span() {
    let _lock = viewport_snapshot_test_lock();
    let _fixture = header::scoped_unseen_changelog_entries_override_for_tests(Vec::new());
    let state = TestState {
        centered_mode: true,
        display_messages: vec![DisplayMessage::user("build it")],
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(crate::bus::BatchProgress {
            session_id: "s".to_string(),
            tool_call_id: "tc".to_string(),
            total: 1,
            completed: 0,
            last_completed: None,
            running: vec![ToolCall {
                id: "batch-1-bash".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({
                    "command": "cargo test --package jcode --lib tui::ui::tests::render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width -- --nocapture --exact with-extra-flags-and-output-to-stretch-the-line"
                }),
                intent: None,
                thought_signature: None,
            }],
            subcalls: vec![crate::bus::BatchSubcallProgress {
                index: 1,
                tool_call: ToolCall {
                    id: "batch-1-bash".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({
                        "command": "cargo test --package jcode --lib tui::ui::tests::render_tool_message_batch_rows_do_not_soft_wrap_on_narrow_width -- --nocapture --exact with-extra-flags-and-output-to-stretch-the-line"
                    }),
                    intent: None,
                    thought_signature: None,
                },
                state: crate::bus::BatchSubcallState::Running,
            }],
        }),
        ..Default::default()
    };

    let prepared = prepare::prepare_messages(&state, 120, 20);
    let batch_rows = live_batch_lines(&prepared);
    let rendered: Vec<String> = batch_rows
        .iter()
        .map(|line| extract_line_text(line))
        .collect();

    assert!(batch_rows.len() >= 2, "rendered={rendered:?}");
    for line in batch_rows {
        let Some(first_span) = line.spans.first() else {
            panic!("missing spans: {rendered:?}");
        };
        assert!(
            !first_span.content.is_empty() && first_span.content.chars().all(|ch| ch == ' '),
            "expected a dedicated padding span for centered live batch rows: {rendered:?}"
        );
    }
}

#[test]
fn test_prepare_messages_shows_live_batch_progress_in_chat_history() {
    let _lock = viewport_snapshot_test_lock();
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "user".to_string(),
            content: "build it".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        }],
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(crate::bus::BatchProgress {
            session_id: "s".to_string(),
            tool_call_id: "tc".to_string(),
            total: 2,
            completed: 1,
            last_completed: Some("read".to_string()),
            running: vec![ToolCall {
                id: "batch-2-bash".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "cargo build --release --workspace"}),
                intent: None,
                thought_signature: None,
            }],
            subcalls: vec![
                crate::bus::BatchSubcallProgress {
                    index: 1,
                    tool_call: ToolCall {
                        id: "batch-1-read".to_string(),
                        name: "read".to_string(),
                        input: serde_json::json!({"file_path": "Cargo.toml"}),
                        intent: None,
                        thought_signature: None,
                    },
                    state: crate::bus::BatchSubcallState::Succeeded,
                },
                crate::bus::BatchSubcallProgress {
                    index: 2,
                    tool_call: ToolCall {
                        id: "batch-2-bash".to_string(),
                        name: "bash".to_string(),
                        input: serde_json::json!({"command": "cargo build --release --workspace"}),
                        intent: None,
                        thought_signature: None,
                    },
                    state: crate::bus::BatchSubcallState::Running,
                },
            ],
        }),
        ..Default::default()
    };

    // The Updates box lists recent commit subjects ("… PR #1440"); they trip the #N check below.
    let _fixture =
        crate::tui::ui::header::scoped_unseen_changelog_entries_override_for_tests(Vec::new());
    let prepared = prepare::prepare_messages(&state, 100, 30);
    let rendered: Vec<String> = prepared
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();

    assert!(
        rendered
            .iter()
            .any(|line| line.contains("⠋ batch · 1/2 done")),
        "missing live batch header in {:?}",
        rendered
    );
    assert!(
        rendered.iter().any(|line| line.contains("… 1 completed")),
        "missing completed subcall summary in {:?}",
        rendered
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("⠋ bash $ cargo build --release --workspace")),
        "missing running batch subcall in {:?}",
        rendered
    );
    assert!(
        rendered
            .iter()
            .all(|line| !line.contains("#1") && !line.contains("#2")),
        "live batch rows should align with completed rows in {:?}",
        rendered
    );
}

#[test]
fn test_prepare_messages_places_live_batch_after_committed_assistant_text() {
    let _guard = crate::storage::lock_test_env();
    clear_test_render_state_for_tests();
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("build it"),
            DisplayMessage::assistant("Let me inspect the relevant files first."),
        ],
        status: ProcessingStatus::RunningTool("batch".to_string()),
        anim_elapsed: 0.0,
        batch_progress: Some(crate::bus::BatchProgress {
            session_id: "s".to_string(),
            tool_call_id: "tc".to_string(),
            total: 1,
            completed: 0,
            last_completed: None,
            running: vec![ToolCall {
                id: "batch-1-read".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "src/main.rs"}),
                intent: None,
                thought_signature: None,
            }],
            subcalls: vec![crate::bus::BatchSubcallProgress {
                index: 1,
                tool_call: ToolCall {
                    id: "batch-1-read".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "src/main.rs"}),
                    intent: None,
                    thought_signature: None,
                },
                state: crate::bus::BatchSubcallState::Running,
            }],
        }),
        ..Default::default()
    };

    let prepared = prepare::prepare_messages(&state, 100, 30);
    let rendered: Vec<String> = prepared
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect();

    let assistant_idx = rendered
        .iter()
        .position(|line| line.contains("Let me inspect the relevant files first."))
        .expect("missing assistant text");
    let batch_idx = rendered
        .iter()
        .position(|line| line.contains("batch · 0/1 done"))
        .expect("missing live batch progress");

    assert!(
        assistant_idx < batch_idx,
        "assistant text should render before live batch block in {:?}",
        rendered
    );
}

#[path = "prepare/batch_tools.rs"]
mod batch_tools;
#[path = "prepare/frame_layout.rs"]
mod frame_layout;
#[path = "prepare/swarm.rs"]
mod swarm;
#[path = "prepare/thinking.rs"]
mod thinking;

#[path = "prepare/reasoning_history.rs"]
mod reasoning_history;

#[path = "prepare_error_tests.rs"]
mod error_rows;

#[path = "prepare_additional_tests.rs"]
mod additional_streaming_hash_default_fallback_invalidates_same_length_frame;
