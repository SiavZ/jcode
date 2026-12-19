// Purpose: Check that live agents render in a footer below the prompt while todo titles and counts stay visible above it.
// Invariants: Run with pinned todos configured, keep agent rows out of the todo budget and clip footer rows to terminal cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/agent_footer.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/ui_agent_footer.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_band.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;
use ratatui::{Terminal, backend::TestBackend};

fn member(index: usize, status: &str) -> crate::protocol::SwarmMemberStatus {
    serde_json::from_value(serde_json::json!({
        "session_id":format!("worker-{index}"), "friendly_name":format!("worker-{index}"),
        "status":status, "task_label":format!("AGENT_ACTION_{index}"),
        "runtime":{"live_status":{"phase":"running_tool", "tool_intent":"AGENT_ACTIVITY"}}
    }))
    .unwrap()
}

fn native(id: &str, status: &str) -> jcode_provider_core::ProviderTask {
    jcode_provider_core::ProviderTask {
        task_id: id.into(),
        run_id: "01".into(),
        description: id.into(),
        kind: "local_agent".into(),
        status: status.into(),
        output: String::new(),
    }
}

fn state() -> TestState {
    let members = vec![member(1, "running"), member(2, "running")];
    let agents: Vec<_> = members.iter().map(TodoCardAgent::from_member).collect();
    TestState {
        input: "PROMPT_FIRST\nPROMPT_LAST".into(),
        cursor_pos: 24,
        suppress_info_widgets: true,
        display_messages: vec![DisplayMessage::assistant("Transcript text")],
        messages_version: 1,
        pinned_todos_payload: Some(
            serde_json::json!({
                "todos":[
                {"id":"a", "content":"TASK_A", "status":"in_progress", "priority":"high", "stage":1,
                     "group":"todo lane", "assigned_to":"worker-1"},
                {"id":"b", "content":"TASK_B", "status":"pending", "priority":"high", "stage":1,
                     "group":"todo lane", "assigned_to":"worker-2"}
                ], "agents":agents
            })
            .to_string(),
        ),
        swarm_members: members,
        native_tasks: vec![native("NATIVE_ACTION", "running")],
        background_task_rows: vec![crate::tui::BackgroundTaskRow {
            task_id: "NATIVE_ACTION".into(),
            label: "workflow: NATIVE_ACTION".into(),
            status: crate::tui::BackgroundTaskRowStatus::Running,
            percent: None,
            completed_at: None,
        }],
        ..Default::default()
    }
}

fn render(state: &TestState, width: u16, height: u16) -> Vec<String> {
    clear_flicker_frame_history_for_tests();
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, state))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

#[test]
fn agent_footer_is_below_multiline_prompt_and_todo_titles_survive_live_agents() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let state = state();
        for (width, height) in [(40, 18), (80, 30), (100, 50)] {
            let rows = render(&state, width, height);
            let text = rows.join("\n");
            let prompt = rows
                .iter()
                .position(|row| row.contains("PROMPT_LAST"))
                .unwrap();
            let first_agent = rows
                .iter()
                .position(|row| row.contains("worker-1"))
                .unwrap();
            let native = rows
                .iter()
                .position(|row| row.contains("NATIVE_ACTION"))
                .unwrap();
            assert!(first_agent > prompt && native > prompt, "{text}");
            assert!(
                rows[..prompt].iter().any(|row| row.contains("TASK_A")),
                "{text}"
            );
            assert!(
                rows[..prompt].iter().any(|row| row.contains("TASK_B")),
                "{text}"
            );
            assert!(
                !rows[..prompt]
                    .iter()
                    .any(|row| row.contains("AGENT_ACTIVITY") || row.contains("NATIVE_ACTION")),
                "{text}"
            );
            assert_eq!(text.matches("NATIVE_ACTION").count(), 1, "{text}");
        }
        let before = state.pinned_todos_payload.clone();
        let _ = render(&state, 80, 30);
        assert_eq!(state.pinned_todos_payload, before);
    });
}

#[test]
fn todos_frame_counts_and_titles_survive_above_the_prompt() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let mut state = state();
        let mut payload: serde_json::Value =
            serde_json::from_str(state.pinned_todos_payload.as_deref().unwrap()).unwrap();
        payload["todos"][0]["content"] =
            serde_json::json!(format!("TASK_A {}", "界面验证".repeat(20)));
        payload["todos"].as_array_mut().unwrap().push(serde_json::json!({
            "id":"done", "content":"TASK_DONE", "status":"completed", "priority":"high", "stage":1
        }));
        state.pinned_todos_payload = Some(payload.to_string());
        for width in [40, 80, 120] {
            let rows = render(&state, width, 40);
            let text = rows.join("\n");
            let top = rows
                .iter()
                .position(|row| row.contains("Todos 1/3"))
                .expect(&text);
            let bottom = rows.iter().position(|row| row.contains('╰')).expect(&text);
            let prompt = rows
                .iter()
                .position(|row| row.contains("PROMPT_LAST"))
                .expect(&text);
            assert!(rows[top].contains('╭') && rows[top].contains('╮'), "{text}");
            assert!(
                rows[bottom].contains('╯') && top < bottom && bottom < prompt,
                "{text}"
            );
            for title in ["TASK_A", "TASK_B", "TASK_DONE"] {
                assert!(
                    rows[top + 1..bottom]
                        .iter()
                        .any(|row| row.contains(title) && row.matches('│').count() == 2),
                    "{text}"
                );
            }
            assert!(
                !rows[top..=bottom]
                    .iter()
                    .any(|row| row.contains("worker-") || row.contains("AGENT_ACTIVITY")),
                "{text}"
            );
            assert!(
                rows[prompt + 1..]
                    .iter()
                    .any(|row| row.contains("worker-1")),
                "{text}"
            );
        }
        for (width, height) in [(16, 8), (24, 12), (40, 18)] {
            let rows = render(&state, width, height);
            let text = rows.join("\n");
            assert!(text.contains("PROMPT_LAST"), "{text}");
            let band = crate::tui::ui::viewport::pinned_todo_band(&state, width, height, 0);
            assert!(band.height() <= height, "{text}");
            assert!(
                band.card
                    .iter()
                    .all(|line| line.width() <= usize::from(width))
            );
        }
    });
}

#[test]
fn agent_footer_keeps_active_native_before_completed_agents_and_clips_cells() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let mut state = state();
        state.swarm_members = (0..12).map(|i| member(i, "completed")).collect();
        state.native_tasks = (0..10)
            .map(|i| native(&format!("finished-{i}"), "completed"))
            .collect();
        state.native_tasks.push(native("NATIVE_ACTION", "running"));
        for width in [1, 4, 8, 16, 24, 40, 80] {
            let lines = crate::tui::ui::agent_footer::lines(&state, width, 6);
            assert!(lines.len() <= 6);
            assert!(lines.iter().all(|line| line.width() <= width as usize));
            if width >= 24 {
                assert!(lines[0].to_string().contains("NATIVE_ACTION"));
                assert!(lines.last().unwrap().to_string().contains("more agents"));
            }
            let _ = render(&state, width, 12);
        }
    });
}

#[test]
fn agent_footer_does_not_spend_todo_budget_on_agent_rows() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let mut state = state();
        state.native_tasks.clear();
        state.background_task_rows.clear();
        state.swarm_members = vec![member(1, "running")];
        state.pinned_todos_payload = Some(
            serde_json::json!({"todos": (0..20).map(|i| {
            serde_json::json!({"id":i.to_string(), "content":format!("VISIBLE_TASK_{i:02}"),
                "status":"pending", "priority":"high"})
        }).collect::<Vec<_>>(), "agents":[TodoCardAgent::from_member(&member(1, "running"))]})
            .to_string(),
        );
        let payload = state.pinned_todos_payload.clone();
        for (height, dialog_open) in [14, 18, 24, 40]
            .into_iter()
            .flat_map(|h| [(h, false), (h, true)])
        {
            state.dialog = dialog_open
                .then(|| std::rc::Rc::new(crate::tui::dialog::Dialog::tasks(Default::default())));
            let visible_tasks = |state: &TestState| {
                let rows = render(state, 80, height);
                if dialog_open {
                    assert!(!rows.iter().any(|row| row.contains("AGENT_ACTION_")));
                }
                rows.into_iter()
                    .filter(|row| row.contains("VISIBLE_TASK_"))
                    .map(|row| row.trim().trim_matches('│').trim().to_string())
                    .collect::<Vec<_>>()
            };
            state.swarm_members = vec![member(1, "running")];
            let before = visible_tasks(&state);
            if height == 40 {
                assert!(before.len() >= 5, "{before:?}");
            }
            state.swarm_members = (0..12).map(|i| member(i, "running")).collect();
            let after = visible_tasks(&state);
            assert_eq!(
                before, after,
                "agent count changed checklist at height {height}"
            );
        }
        assert_eq!(state.pinned_todos_payload, payload);
    });
}

#[test]
fn agent_footer_keeps_ordinary_workflow_named_shells_in_the_task_band() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let mut state = state();
        state
            .background_task_rows
            .push(crate::tui::BackgroundTaskRow {
                task_id: "shell".into(),
                label: "workflow-build".into(),
                percent: None,
                status: crate::tui::BackgroundTaskRowStatus::Running,
                completed_at: None,
            });
        let (top, _) = crate::tui::ui::viewport::pinned_todo_band_lines(&state, 80, 30);
        assert!(
            top.iter()
                .any(|line| line.to_string().contains("workflow-build"))
        );
        assert!(
            !crate::tui::ui::agent_footer::lines(&state, 80, 6)
                .iter()
                .any(|line| line.to_string().contains("workflow-build"))
        );
    });
}

#[test]
fn short_viewport_keeps_todo_count_before_the_live_agent_footer() {
    super::pinned_todo_regressions::with_pinned_todos_config(|| {
        let mut state = state();
        state.input = "COMPOSER".into();
        state.cursor_pos = state.input.len();
        state.swarm_members.truncate(1);
        state.native_tasks.clear();
        state.background_task_rows.clear();

        let rows = render(&state, 42, 9);
        let text = rows.join("\n");
        let title = rows
            .iter()
            .position(|row| row.contains("Todos 0/2"))
            .expect(&text);
        let prompt = rows
            .iter()
            .position(|row| row.contains("COMPOSER"))
            .expect(&text);
        let worker = rows
            .iter()
            .position(|row| row.contains("worker-1"))
            .expect(&text);
        assert!(title < prompt && prompt < worker, "{text}");
    });
}
