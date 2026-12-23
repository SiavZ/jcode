// Purpose: Verify /agent parsing, completion, offline dispatch and remote control messages.
// Invariants: Paths and /agents stay distinct. Profile requests never replace the active turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_sources.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_picker.rs
// └── crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_sources.rs
use super::*;
use crate::tui::app::agent_profiles::agent_profile_args;

#[test]
fn agent_profile_tokens_do_not_capture_agents_or_paths() {
    assert_eq!(agent_profile_args("/agent"), Some(vec![]));
    assert_eq!(
        agent_profile_args(" /agent\tresearch "),
        Some(vec!["research".into()])
    );
    for input in [
        "/agents",
        "/agents review",
        "/agent.md",
        "/agent/research",
        "hello /agent",
    ] {
        assert!(agent_profile_args(input).is_none(), "{input}");
    }
}

#[test]
fn agent_profile_registry_completion_help_and_offline_dispatch() {
    let mut app = create_test_app();
    assert!(crate::tui::app::registered_command_names().any(|name| name == "/agent"));
    assert!(App::command_accepts_args("/agent"));
    assert!(
        app.get_suggestions_for("/agent re")
            .iter()
            .any(|(name, _)| name == "/agent reload")
    );
    assert!(app.command_help("agent").unwrap().contains("next turn"));
    assert!(app.command_help("agents").unwrap().contains("role"));
    assert!(crate::tui::app::commands_dispatch::dispatch_local_command(
        &mut app,
        "/agent research"
    ));
    assert!(
        app.display_messages()
            .last()
            .unwrap()
            .content
            .contains("connected jcode server")
    );
    assert!(!app.pending_turn);
}

#[test]
fn remote_agent_profile_commands_are_control_traffic_even_while_busy() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.is_remote = true;
    app.is_processing = true;
    app.current_message_id = Some(999);
    app.input = "/agent research".into();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.agent_profile_request_ids.len(), 1);
    assert!(!app.pending_turn);
    let id = *app.agent_profile_request_ids.iter().next().unwrap();
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id,
            message: "Session is busy. Retry after the current turn.".into(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(app.agent_profile_request_ids.is_empty());
    assert!(app.is_processing);
    assert_eq!(app.current_message_id, Some(999));
    assert!(
        app.display_messages()
            .last()
            .unwrap()
            .content
            .contains("busy")
    );

    app.input = "/agent".into();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    let id = *app.agent_profile_request_ids.iter().next().unwrap();
    app.handle_server_event(
        crate::protocol::ServerEvent::RuntimeCommandResult {
            id,
            command: "agent".into(),
            data: serde_json::json!({"current": "research", "available": ["research"]}),
            message: "Current agent profile: research".into(),
        },
        &mut remote,
    );
    assert!(app.agent_profile_request_ids.is_empty());
    assert!(app.is_processing);
    assert_eq!(app.current_message_id, Some(999));
    assert_eq!(
        app.display_messages().last().unwrap().content,
        "Current agent profile: research"
    );
}

#[test]
fn prepared_agent_profile_input_uses_runtime_not_a_prompt() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    rt.block_on(crate::tui::app::remote::submit_remote_slash_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: vec![],
            raw_input: "/agent off".into(),
            expanded: "/agent off".into(),
            images: vec![],
        },
    ))
    .unwrap();
    assert_eq!(app.agent_profile_request_ids.len(), 1);
    assert!(!app.pending_turn);
    assert!(!app.is_processing);
}

fn profile_reply(id: u64, current: Option<&str>, names: &[&str]) -> crate::protocol::ServerEvent {
    profile_reply_with_sources(
        id,
        current,
        names,
        vec![
            serde_json::json!({"id":"file:/workspace/AGENTS.md", "kind":"agents_md", "label":"Project AGENTS.md", "path":"/workspace/AGENTS.md", "available":true, "included":false}),
            serde_json::json!({"id":"file:/home/test/AGENTS.md", "kind":"agents_md", "label":"Home AGENTS.md", "path":"/home/test/AGENTS.md", "available":true, "included":false}),
        ],
    )
}

fn profile_reply_with_sources(
    id: u64,
    current: Option<&str>,
    names: &[&str],
    sources: Vec<serde_json::Value>,
) -> crate::protocol::ServerEvent {
    let included: Vec<_> = sources
        .iter()
        .filter(|source| source["included"] == true)
        .map(|source| source["id"].clone())
        .collect();
    crate::protocol::ServerEvent::RuntimeCommandResult {
        id,
        command: "agent".into(),
        data: serde_json::json!({"current": current, "available": names, "changed": false,
            "included_sources":included, "instruction_sources":sources,
            "instruction_source_notice":"Provider-native instructions may still apply outside Jcode control."}),
        message: "Profiles listed".into(),
    }
}

async fn open_profiles_from_agents(
    app: &mut App,
    remote: &mut crate::tui::backend::RemoteConnection,
) -> u64 {
    app.input = "/agents".into();
    app.cursor_pos = app.input.len();
    app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), remote)
        .await
        .unwrap();
    let picker = app.inline_interactive_state.as_mut().expect("agents root");
    assert!(
        picker
            .entries
            .iter()
            .any(|entry| matches!(entry.action, crate::tui::PickerAction::AgentTarget(_)))
    );
    picker.selected = picker
        .entries
        .iter()
        .position(|entry| matches!(entry.action, crate::tui::PickerAction::AgentProfiles))
        .unwrap();
    app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), remote)
        .await
        .unwrap();
    app.agent_profile_picker_request_id
        .expect("server discovery request")
}

async fn read_profile_wire(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
) -> serde_json::Value {
    use tokio::io::AsyncBufReadExt;
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["type"], "runtime_command");
    assert_eq!(request["command"], "agent");
    request
}

fn render_profiles(app: &App) -> String {
    render_profiles_at(app, 120, 40)
}

fn render_profiles_at(app: &App, width: u16, height: u16) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, app as &dyn crate::tui::TuiState))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[path = "agent_profile_commands/profile_picker.rs"]
mod profile_picker;
#[path = "agent_profile_commands/profile_sources.rs"]
mod profile_sources;
