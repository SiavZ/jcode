// Purpose: Exercise profile selection, cancellation and old-server errors from /agents.
// Invariants: Only an explicit choice changes the session. Stale replies preserve the current turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_picker.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn agents_profiles_render_none_and_apply_only_explicit_runtime_choice() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        assert_eq!(
            read_profile_wire(&mut reader).await["args"],
            serde_json::json!([])
        );
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert_eq!(
            app.agent_profile_request_ids.len(),
            1,
            "loading Enter is inert"
        );
        app.handle_server_event(
            profile_reply(id, None, &["reviewer", "research"]),
            &mut remote,
        );
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert_eq!(picker.entries[0].name, "None");
        assert_eq!(picker.selected, 0);
        assert!(picker.entries[0].is_current);
        assert!(picker.entries.iter().all(|entry| !entry.is_default));
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.session.agent_profile.is_none());
        let rendered = render_profiles(&app);
        assert!(rendered.contains("None"), "{rendered}");
        assert!(rendered.contains("research"), "{rendered}");
        app.handle_remote_key(KeyCode::Down, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(
            app.agent_profile_request_ids.is_empty(),
            "choosing a profile only opens a draft"
        );
        assert!(app.showing_agent_profile_sources());
        let rendered = render_profiles(&app);
        for text in [
            "Instruction sources: research",
            "Profile alone by default",
            "Jcode-loaded Markdown",
            "Base instructions, tool protocol",
            "Provider-native",
            "[ ] Project AGENTS.md",
            "[ ] Home AGENTS.md",
            "Apply",
            "Cancel",
        ] {
            assert!(rendered.contains(text), "missing {text}: {rendered}");
        }
        assert_eq!(
            app.inline_interactive_state
                .as_ref()
                .unwrap()
                .selected_entry()
                .unwrap()
                .name,
            "Apply"
        );
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        let request = read_profile_wire(&mut reader).await;
        assert_eq!(
            request["args"],
            serde_json::json!(["--select", "research", "[]"])
        );
        assert!(
            app.showing_agent_profile_sources(),
            "wait for authoritative success"
        );
        app.handle_server_event(
            profile_reply(
                request["id"].as_u64().unwrap(),
                Some("research"),
                &["research"],
            ),
            &mut remote,
        );
        assert!(app.inline_interactive_state.is_none());
        assert!(!app.pending_turn);
        assert!(!app.is_processing);
        assert!(
            app.session.agent_profile.is_none(),
            "no optimistic local mutation"
        );
    });
}

#[test]
fn agents_profiles_saved_current_is_session_only_and_none_sends_off_while_busy() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.is_remote = true;
        app.is_processing = true;
        app.current_message_id = Some(999);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(
            profile_reply(id, Some("deleted-snapshot"), &["research"]),
            &mut remote,
        );
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert_eq!(picker.selected_entry().unwrap().name, "deleted-snapshot");
        assert!(picker.selected_entry().unwrap().is_current);
        assert!(!picker.schema().shows_default_shortcut_hint);
        app.agent_models_global_scope = true;
        app.handle_remote_key(KeyCode::Char('g'), KeyModifiers::CONTROL, &mut remote)
            .await
            .unwrap();
        assert!(app.agent_models_global_scope);
        assert!(app.showing_agent_profiles());
        // Selecting current edits its sources without implicitly reloading a deleted snapshot.
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.showing_agent_profile_sources());
        app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(app.inline_interactive_state.is_none());

        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(
            profile_reply(id, Some("deleted-snapshot"), &[]),
            &mut remote,
        );
        app.handle_remote_key(KeyCode::Home, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        let request = read_profile_wire(&mut reader).await;
        assert_eq!(request["args"], serde_json::json!(["off"]));
        let id = request["id"].as_u64().unwrap();
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id,
                message: "Session is busy".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(999));
        assert!(!app.pending_turn);
        assert!(app.agent_profile_request_ids.is_empty());
    });
}

#[test]
fn agents_profiles_cancel_stale_discovery_and_session_switch_do_not_mutate() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let first = open_profiles_from_agents(&mut app, &mut remote).await;
        app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(app.agent_profile_picker_request_id.is_none());
        assert!(app.inline_interactive_state.is_none());
        let second = open_profiles_from_agents(&mut app, &mut remote).await;
        app.handle_server_event(profile_reply(first, Some("old"), &["old"]), &mut remote);
        assert_eq!(app.agent_profile_picker_request_id, Some(second));
        assert!(
            !app.inline_interactive_state
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.name == "old")
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::SessionId {
                session_id: "different-session".into(),
            },
            &mut remote,
        );
        assert!(app.agent_profile_picker_request_id.is_none());
        app.is_processing = true;
        app.current_message_id = Some(999);
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: second,
                message: "Unknown runtime command".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(999));
        assert!(app.inline_interactive_state.is_none());
        assert!(app.session.agent_profile.is_none());
        assert!(app.agent_profile_request_ids.is_empty());
    });
}

#[test]
fn agents_profiles_old_server_error_stays_visible_without_ending_turn() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        app.is_processing = true;
        app.current_message_id = Some(999);
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id,
                message: "Unknown runtime command: agent".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(app.showing_agent_profiles());
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert_eq!(picker.entries[0].name, "Instruction profiles unavailable");
        let option = picker.entries[0].active_option().unwrap();
        assert!(!option.available);
        assert!(option.detail.contains("Unknown runtime command: agent"));
        assert!(option.detail.starts_with("Server upgrade required"));
        let rendered = render_profiles(&app);
        assert!(rendered.contains("Instruction profiles unavailable"));
        assert!(rendered.contains("Server upgrade required"), "{rendered}");
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(app.showing_agent_profiles());
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.session.agent_profile.is_none());
        app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        assert!(app.inline_interactive_state.is_none());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id,
                message: "Agent is busy; try again".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        let rendered = render_profiles(&app);
        assert!(rendered.contains("Reopen /agents to retry"), "{rendered}");
        assert!(!rendered.contains("Server upgrade required"), "{rendered}");
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(999));
        assert!(!app.pending_turn);
    });
}
