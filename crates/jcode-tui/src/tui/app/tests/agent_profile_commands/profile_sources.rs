// Purpose: Drive saved and current profile drafts, apply retries and narrow-screen rendering.
// Invariants: Cancel sends nothing. Missing metadata and stale replies cannot apply a draft.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/agent_profile_commands/profile_sources.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

async fn profile_key(
    app: &mut App,
    remote: &mut crate::tui::backend::RemoteConnection,
    code: KeyCode,
) {
    app.handle_remote_key(code, KeyModifiers::empty(), remote)
        .await
        .unwrap();
}

async fn assert_no_profile_wire(reader: &mut (impl tokio::io::AsyncBufRead + Unpin)) {
    use tokio::io::AsyncBufReadExt;
    let mut line = String::new();
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(25),
            reader.read_line(&mut line)
        )
        .await
        .is_err(),
        "unexpected wire request: {line}"
    );
}

#[test]
fn agent_profile_sources_cancel_current_saved_options_and_switch_defaults_are_drafts() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(profile_reply_with_sources(id, Some("research"), &["research", "reviewer"], vec![
            serde_json::json!({"id":"file:/workspace/AGENTS.md", "kind":"agents_md", "label":"Project AGENTS.md", "path":"/workspace/AGENTS.md", "available":true, "included":true}),
        ]), &mut remote);
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert!(render_profiles(&app).contains("[x] Project AGENTS.md"));
        profile_key(&mut app, &mut remote, KeyCode::Home).await;
        profile_key(&mut app, &mut remote, KeyCode::Char(' ')).await;
        assert!(render_profiles(&app).contains("[ ] Project AGENTS.md"));
        profile_key(&mut app, &mut remote, KeyCode::Esc).await;
        assert!(app.showing_agent_profiles());
        assert_eq!(app.inline_interactive_state.as_ref().unwrap().selected_entry().unwrap().name, "research");
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert!(render_profiles(&app).contains("[x] Project AGENTS.md"), "cancel must discard edits");
        profile_key(&mut app, &mut remote, KeyCode::End).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert!(app.showing_agent_profiles(), "Cancel returns to the unchanged list");
        profile_key(&mut app, &mut remote, KeyCode::Down).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let rendered = render_profiles(&app);
        assert!(rendered.contains("Instruction sources: reviewer"), "{rendered}");
        assert!(rendered.contains("[ ] Project AGENTS.md"));
        assert!(!rendered.contains("[x] Project AGENTS.md"));
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.session.agent_profile.is_none());
        assert_no_profile_wire(&mut reader).await;
    });
}

#[test]
fn agent_profile_sources_apply_error_retry_and_session_stale_reply_preserve_state() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        app.is_processing = true;
        app.current_message_id = Some(999);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(profile_reply(id, None, &["research"]), &mut remote);
        profile_key(&mut app, &mut remote, KeyCode::Down).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        profile_key(&mut app, &mut remote, KeyCode::Home).await;
        profile_key(&mut app, &mut remote, KeyCode::Char(' ')).await;
        profile_key(&mut app, &mut remote, KeyCode::End).await;
        profile_key(&mut app, &mut remote, KeyCode::Up).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let first = read_profile_wire(&mut reader).await;
        assert_eq!(
            first["args"],
            serde_json::json!(["--select", "research", "[\"file:/workspace/AGENTS.md\"]"])
        );
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert_no_profile_wire(&mut reader).await;
        let first_id = first["id"].as_u64().unwrap();
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: first_id,
                message: "Session is busy; try again".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        let rendered = render_profiles(&app);
        assert!(
            rendered.contains("Session is busy; try again"),
            "{rendered}"
        );
        assert!(rendered.contains("[x] Project AGENTS.md"));
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(999));
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let second = read_profile_wire(&mut reader).await;
        let second_id = second["id"].as_u64().unwrap();
        assert_eq!(second["args"], first["args"]);
        app.handle_server_event(profile_reply(first_id, Some("old"), &["old"]), &mut remote);
        assert!(
            app.showing_agent_profile_sources(),
            "a stale success cannot close a newer Apply"
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::SessionId {
                session_id: "other-session".into(),
            },
            &mut remote,
        );
        assert!(app.inline_interactive_state.is_none());
        let next = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(profile_reply(next, None, &["reviewer"]), &mut remote);
        profile_key(&mut app, &mut remote, KeyCode::Down).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        app.handle_server_event(
            profile_reply(second_id, Some("research"), &["research"]),
            &mut remote,
        );
        let rendered = render_profiles(&app);
        assert!(
            rendered.contains("Instruction sources: reviewer"),
            "{rendered}"
        );
        assert!(app.showing_agent_profile_sources());
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(999));
        assert!(app.session.agent_profile.is_none());
        profile_key(&mut app, &mut remote, KeyCode::Esc).await;
        assert_no_profile_wire(&mut reader).await;
    });
}

#[test]
fn agent_profile_sources_current_apply_preserves_snapshot_and_rejects_stale_profile() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(profile_reply_with_sources(id, Some("deleted-profile"), &[], vec![
            serde_json::json!({"id":"file:/gone/AGENTS.md", "kind":"agents_md", "label":"Saved AGENTS.md", "path":"/gone/AGENTS.md", "available":false, "included":true}),
            serde_json::json!({"id":"file:/missing/overlay.md", "kind":"prompt_overlay", "label":"Missing overlay", "path":"/missing/overlay.md", "available":false, "included":false}),
        ]), &mut remote);
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let rendered = render_profiles(&app);
        assert!(rendered.contains("[x] Saved AGENTS.md"));
        assert!(rendered.contains("saved snapshot, file unavailable"));
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let request = read_profile_wire(&mut reader).await;
        assert_eq!(request["args"], serde_json::json!(["--sources", "deleted-profile", "[\"file:/gone/AGENTS.md\"]"]));
        app.handle_server_event(crate::protocol::ServerEvent::Error {
            id: request["id"].as_u64().unwrap(), message: "Current profile changed; reopen /agents before editing sources".into(), retry_after_secs: None, server_resumes: false,
        }, &mut remote);
        let rendered = render_profiles(&app);
        assert!(rendered.contains("Current profile changed"), "{rendered}");
        assert!(rendered.contains("[x] Saved AGENTS.md"), "stale-profile rejection keeps the draft");
        assert!(app.session.agent_profile.is_none(), "no optimistic mutation of the other client's profile");
        profile_key(&mut app, &mut remote, KeyCode::Home).await;
        profile_key(&mut app, &mut remote, KeyCode::Char(' ')).await;
        profile_key(&mut app, &mut remote, KeyCode::Down).await;
        profile_key(&mut app, &mut remote, KeyCode::Char(' ')).await;
        assert!(render_profiles(&app).contains("[ ] Missing overlay"), "unavailable extras cannot be enabled");
        profile_key(&mut app, &mut remote, KeyCode::End).await;
        profile_key(&mut app, &mut remote, KeyCode::Up).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert_eq!(read_profile_wire(&mut reader).await["args"], serde_json::json!(["--sources", "deleted-profile", "[]"]));
    });
}

#[test]
fn agent_profile_sources_old_additive_daemon_metadata_fails_closed() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        app.handle_server_event(
            crate::protocol::ServerEvent::RuntimeCommandResult {
                id,
                command: "agent".into(),
                data: serde_json::json!({"current":null,"available":["research"]}),
                message: "legacy list".into(),
            },
            &mut remote,
        );
        let rendered = render_profiles(&app);
        assert!(rendered.contains("Server upgrade required"), "{rendered}");
        assert!(rendered.contains("Instruction profiles unavailable"));
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert!(app.agent_profile_request_ids.is_empty());
        assert!(app.session.agent_profile.is_none());
        assert_no_profile_wire(&mut reader).await;
    });
}

#[test]
fn agent_profile_sources_eighty_columns_wrap_scope_and_keep_controls_visible() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    rt.block_on(async {
        app.onboarding_flow = None;
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut reader = tokio::io::BufReader::new(remote.take_dummy_peer().unwrap());
        let id = open_profiles_from_agents(&mut app, &mut remote).await;
        read_profile_wire(&mut reader).await;
        let mut reply = profile_reply_with_sources(id, None, &["research"], (0..30).map(|index|
            serde_json::json!({"id":format!("file:/workspace/{index}/AGENTS.md"), "kind":"agents_md",
                "label":format!("Project {index} AGENTS.md"), "path":format!("/workspace/{index}/AGENTS.md"),
                "available":true,"included":false})).collect());
        if let crate::protocol::ServerEvent::RuntimeCommandResult { data, .. } = &mut reply {
            data["instruction_source_notice"] = serde_json::json!("This controls Jcode-loaded instructions only. The provider still loads and manages its own native instruction files.");
        }
        app.handle_server_event(reply, &mut remote);
        profile_key(&mut app, &mut remote, KeyCode::Down).await;
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        let rendered = render_profiles_at(&app, 80, 24);
        for text in ["Instruction sources: research", "Profile alone by default", "Jcode-loaded Markdown", "Base instructions, tool protocol", "provider still loads", "native instruction files", "[ ] Project", "▸ Apply", "Cancel"] {
            assert!(rendered.contains(text), "missing {text}: {rendered}");
        }
        assert!(!rendered.contains("[x]"), "new profile extras must all be OFF");
        profile_key(&mut app, &mut remote, KeyCode::Home).await;
        assert!(render_profiles_at(&app, 80, 24).contains("▸ [ ] Project 0 AGENTS.md"));
        let global = app.agent_models_global_scope;
        app.handle_remote_key(KeyCode::Char('g'), KeyModifiers::CONTROL, &mut remote).await.unwrap();
        assert_eq!(app.agent_models_global_scope, global);
        profile_key(&mut app, &mut remote, KeyCode::End).await;
        assert!(render_profiles_at(&app, 80, 24).contains("▸ Cancel"));
        profile_key(&mut app, &mut remote, KeyCode::Enter).await;
        assert!(app.showing_agent_profiles());
        assert_no_profile_wire(&mut reader).await;
    });
}
