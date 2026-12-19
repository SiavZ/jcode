// Purpose: Check the command registry against the SSH matrix and inspect emitted requests.
// Invariants: Recognized unsupported commands must fail closed while remote skills still reach the host.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── docs/ssh-slash-commands.md
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn ssh_slash_capability_matrix_covers_entire_registry() {
    let matrix = include_str!("../../../../../../../docs/ssh-slash-commands.md");
    for command in app_mod::registered_command_names() {
        assert!(
            matrix.contains(&format!("`{command}`")),
            "missing {command}"
        );
    }
}

#[test]
fn ssh_alternate_slash_input_uses_wire_dispatch_not_agent_prompt() {
    if app_mod::commands_dispatch::ssh_test_runs_in_child(
        "ssh_alternate_slash_input_uses_wire_dispatch_not_agent_prompt",
    ) {
        return;
    }
    let mut app = app_mod::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        use tokio::io::AsyncBufReadExt;
        let mut remote = RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut peer = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        for (command, expected) in [
            ("/compact", "compact"),
            ("/rename remote title", "rename_session"),
            ("/memory on", "set_feature"),
            ("/model refresh", "refresh_models"),
            ("/git status", "input_shell"),
            ("/auth", "runtime_command"),
            ("/refresh-model-list", "runtime_command"),
            ("/logout openai", "runtime_command"),
            ("/context", "runtime_command"),
            ("/overnight status", "runtime_command"),
        ] {
            submit_remote_slash_input(
                &mut app,
                &mut remote,
                input::PreparedInput {
                    routing_input: None,
                    image_markers: Default::default(),
                    pasted_contents: Vec::new(),
                    raw_input: command.to_string(),
                    expanded: command.to_string(),
                    images: Vec::new(),
                },
            )
            .await
            .unwrap();
            let mut line = String::new();
            tokio::time::timeout(std::time::Duration::from_secs(1), peer.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["type"], expected, "{command}: {line}");
            if command == "/git status" {
                assert_eq!(request["command"], "git status --short --branch");
            }
            if command == "/logout openai" {
                assert_eq!(request["command"], "logout");
                assert_eq!(request["args"], serde_json::json!(["openai"]));
            }
            assert!(!app.pending_turn);
        }
        let next_id = remote.next_request_id_for_test();
        let images = vec![("image/png".to_string(), "attachment".to_string())];
        submit_remote_slash_input(
            &mut app,
            &mut remote,
            input::PreparedInput {
                routing_input: None,
                image_markers: Default::default(),
                pasted_contents: Vec::new(),
                raw_input: "/local".to_string(),
                expanded: "/local".to_string(),
                images: images.clone(),
            },
        )
        .await
        .unwrap();
        assert_eq!(app.input, "/local [image 1]");
        assert_eq!(app.pending_images, images);
        assert_eq!(remote.next_request_id_for_test(), next_id);
    });
}

#[test]
fn ssh_poke_hotkey_controls_daemon_instead_of_local_todos() {
    if app_mod::commands_dispatch::ssh_test_runs_in_child(
        "ssh_poke_hotkey_controls_daemon_instead_of_local_todos",
    ) {
        return;
    }
    let mut app = app_mod::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut remote = RemoteConnection::dummy();
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = BufReader::new(reader);
        for (enabled, busy, args) in [
            (true, false, vec!["off"]),
            (true, true, vec!["off"]),
            (false, true, vec!["on"]),
            (false, false, vec![]),
        ] {
            app.auto_poke_incomplete_todos = enabled;
            app.is_processing = busy;
            app.handle_remote_key(KeyCode::Char('p'), KeyModifiers::CONTROL, &mut remote)
                .await
                .unwrap();
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(1), reader.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["type"], "runtime_command");
            assert_eq!(request["command"], "poke");
            assert_eq!(request["args"], serde_json::json!(args));
            assert!(app.queued_messages.is_empty());
            assert_eq!(
                app.auto_poke_incomplete_todos, enabled,
                "wait for daemon acknowledgement"
            );
        }
    });
}

#[test]
fn ssh_host_loop_and_usage_commands_send_structured_requests() {
    if app_mod::commands_dispatch::ssh_test_runs_in_child(
        "ssh_host_loop_and_usage_commands_send_structured_requests",
    ) {
        return;
    }
    let mut app = app_mod::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut remote = RemoteConnection::dummy();
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = BufReader::new(reader);
        for (input, command, args) in [
            ("/config view", "config", vec!["view"]),
            ("/fast default off", "fast_default", vec!["off"]),
            ("/open README.md", "open", vec!["README.md"]),
            ("/poke status", "poke", vec!["status"]),
            ("/improve plan", "improve", vec!["plan"]),
            ("/refactor stop", "refactor", vec!["stop"]),
            ("/fix", "fix", vec![]),
            ("/usage", "ssh_account", vec!["usage"]),
            (
                "/reset usage limits openai",
                "ssh_account",
                vec!["reset", "usage", "limits", "openai"],
            ),
        ] {
            submit_remote_slash_input(
                &mut app,
                &mut remote,
                input::PreparedInput {
                    routing_input: None,
                    image_markers: Default::default(),
                    pasted_contents: Vec::new(),
                    raw_input: input.into(),
                    expanded: input.into(),
                    images: Vec::new(),
                },
            )
            .await
            .unwrap();
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(1), reader.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["type"], "runtime_command", "{input}");
            assert_eq!(request["command"], command, "{input}");
            assert_eq!(request["args"], serde_json::json!(args), "{input}");
            assert!(app.pending_prompt_before_history.is_none(), "{input}");
            assert!(!app.pending_turn, "{input}");
        }
    });
}

#[test]
fn ssh_registered_unimplemented_command_fails_closed_but_skills_reach_server() {
    if app_mod::commands_dispatch::ssh_test_runs_in_child(
        "ssh_registered_unimplemented_command_fails_closed_but_skills_reach_server",
    ) {
        return;
    }
    let mut app = app_mod::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut remote = RemoteConnection::dummy();
        // No history makes normal remote prompts queue without a wire
        // send, providing a direct distinction from rejected commands.
        for command in [
            "/desktop",
            "/workspace",
            "/ssh other-host",
            "/onboarding-sim",
            "/update-rehearsal",
        ] {
            let next_id = remote.next_request_id_for_test();
            submit_remote_slash_input(
                &mut app,
                &mut remote,
                input::PreparedInput {
                    routing_input: None,
                    image_markers: Default::default(),
                    pasted_contents: Vec::new(),
                    raw_input: command.to_string(),
                    expanded: command.to_string(),
                    images: Vec::new(),
                },
            )
            .await
            .unwrap();
            assert!(app.pending_prompt_before_history.is_none(), "{command}");
            assert_eq!(remote.next_request_id_for_test(), next_id);
            assert!(
                app.display_messages()
                    .last()
                    .unwrap()
                    .content
                    .contains("SSH")
            );
        }
        for command in [
            "/future remote skill /context",
            "/home/vm/notes",
            "/improve-custom-skill",
            "/plan-custom-skill",
            "/refactor-custom-skill",
        ] {
            submit_remote_slash_input(
                &mut app,
                &mut remote,
                input::PreparedInput {
                    routing_input: None,
                    image_markers: Default::default(),
                    pasted_contents: Vec::new(),
                    raw_input: command.to_string(),
                    expanded: command.to_string(),
                    images: Vec::new(),
                },
            )
            .await
            .unwrap();
            assert_eq!(
                app.pending_prompt_before_history.take().unwrap().expanded,
                command
            );
            assert!(!app.pending_turn);
        }
    });
}
