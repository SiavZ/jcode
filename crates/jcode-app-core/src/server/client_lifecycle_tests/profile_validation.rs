// Purpose: Exercise YAML snapshots, invalid selection and profile mutation during a registered turn.
// Invariants: Retain saved profile contents on rejection even when the agent mutex is available.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/profile_validation.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn agent_profile_socket_yaml_frontmatter_body_snapshot_reload_and_errors() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let project = tempfile::TempDir::new().unwrap();
    const BODY_V1: &str = "  SOCKET_YAML_BODY_V1_59271\n\nKeep this trailing space. \n";
    const BODY_V2: &str = "\nSOCKET_YAML_BODY_V2_83164\n  Preserve indentation.\n";
    let header_v1 = "---\ndescription: SOCKET_YAML_DESCRIPTION_V1_73418\nmode: subagent\nname: SOCKET_YAML_NOT_FILENAME_62893\nmodel: socket-yaml-model-v1-47382\npermission:\n  edit: deny\nx_socket_header_v1_95231: ignored\n---\n";
    let header_v2 = "---\ndescription: SOCKET_YAML_DESCRIPTION_V2_37285\nmode: primary\nname: SOCKET_YAML_NOT_FILENAME_V2_54718\nmodel: socket-yaml-model-v2-93841\npermission:\n  edit: allow\nx_socket_header_v2_82649: ignored\n---\n";
    let profile_path = write_profile(
        &project.path().join(".jcode/agents"),
        "socket-profile",
        &format!("{header_v1}{BODY_V1}"),
    );
    let fixture = SystemPromptSocketFixture::new();
    let mut client = ProfileClient::connect(&fixture);
    client
        .send(json!({"type":"subscribe", "id":601, "working_dir":project.path()}))
        .await;
    client.done(601).await;
    let session_id = client.session_id(602).await;
    let baseline = client.message_prompt(&fixture, 603).await;
    assert!(baseline.contains("You are Jcode."));
    assert!(!baseline.contains(BODY_V1));

    client
        .send(json!({"type":"runtime_command", "id":604, "command":"agent", "args":["--select", "socket-profile", "[]"]}))
        .await;
    let ServerEvent::RuntimeCommandResult {
        data: selected,
        message,
        ..
    } = client
        .until(|event| matches!(event, ServerEvent::RuntimeCommandResult { id: 604, .. }))
        .await
    else {
        unreachable!()
    };
    assert!(message.starts_with("Agent profile socket-profile applied."));
    assert!(message.contains("Markdown instructions take effect next turn."));
    assert!(
        message
            .contains("Ignored YAML frontmatter fields: mode, model, permission, x_socket_header_")
    );
    assert!(message.contains("The Markdown instruction body still applies."));
    assert!(!message.contains("settings are not applied"));
    assert_eq!(selected["current"], "socket-profile");
    assert_eq!(selected["changed"], true);
    assert_eq!(selected["effective"], "next_turn");
    assert_saved_profile(&session_id, BODY_V1);
    let selected_prompt = client.message_prompt(&fixture, 605).await;
    assert!(selected_prompt.contains("You are Jcode."));
    assert!(selected_prompt.contains(BODY_V1));
    for metadata in [
        "SOCKET_YAML_DESCRIPTION_V1_73418",
        "SOCKET_YAML_NOT_FILENAME_62893",
        "socket-yaml-model-v1-47382",
        "x_socket_header_v1_95231",
    ] {
        assert!(
            !selected_prompt.contains(metadata),
            "leaked metadata: {metadata}"
        );
    }

    std::fs::write(&profile_path, format!("{header_v2}{BODY_V2}")).unwrap();
    let frozen = client.message_prompt(&fixture, 606).await;
    assert!(frozen.contains(BODY_V1));
    assert!(!frozen.contains(BODY_V2));
    assert_saved_profile(&session_id, BODY_V1);

    client
        .send(json!({"type":"runtime_command", "id":607, "command":"agent", "args":["reload"]}))
        .await;
    let ServerEvent::RuntimeCommandResult {
        data: reloaded,
        message,
        ..
    } = client
        .until(|event| matches!(event, ServerEvent::RuntimeCommandResult { id: 607, .. }))
        .await
    else {
        unreachable!()
    };
    assert!(message.starts_with("Agent profile socket-profile applied."));
    assert!(message.contains("Markdown instructions take effect next turn."));
    assert!(
        message
            .contains("Ignored YAML frontmatter fields: mode, model, permission, x_socket_header_")
    );
    assert!(message.contains("The Markdown instruction body still applies."));
    assert!(!message.contains("settings are not applied"));
    assert_eq!(reloaded["current"], "socket-profile");
    assert_eq!(reloaded["changed"], true);
    assert_saved_profile(&session_id, BODY_V2);
    let reloaded_prompt = client.message_prompt(&fixture, 608).await;
    assert!(reloaded_prompt.contains("You are Jcode."));
    assert!(reloaded_prompt.contains(BODY_V2));
    assert!(!reloaded_prompt.contains(BODY_V1));
    for metadata in [
        "SOCKET_YAML_DESCRIPTION_V2_37285",
        "SOCKET_YAML_NOT_FILENAME_V2_54718",
        "socket-yaml-model-v2-93841",
        "x_socket_header_v2_82649",
    ] {
        assert!(
            !reloaded_prompt.contains(metadata),
            "leaked metadata: {metadata}"
        );
    }

    for (id, invalid) in [
        (
            609,
            "---\ndescription: [unterminated\n---\nSOCKET_YAML_INVALID_BODY_41973",
        ),
        (
            611,
            "---\ndescription: SOCKET_YAML_EMPTY_BODY_63824\n---\n \n\t",
        ),
    ] {
        std::fs::write(&profile_path, invalid).unwrap();
        let before = fixture.captured.lock().unwrap().len();
        client
            .send(json!({"type":"runtime_command", "id":id, "command":"agent", "args":["reload"]}))
            .await;
        client.error(id).await;
        assert_eq!(fixture.captured.lock().unwrap().len(), before);
        assert_saved_profile(&session_id, BODY_V2);
        let unchanged = client.message_prompt(&fixture, id + 1).await;
        assert!(unchanged.contains("You are Jcode."));
        assert!(unchanged.contains(BODY_V2));
        assert!(!unchanged.contains("SOCKET_YAML_INVALID_BODY_41973"));
        assert!(!unchanged.contains("SOCKET_YAML_EMPTY_BODY_63824"));
    }
    client.close().await;
}

#[tokio::test]
async fn agent_profile_socket_rejects_invalid_selection_and_existing_session_replacement() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let project = tempfile::TempDir::new().unwrap();
    let project_agents = project.path().join(".jcode/agents");
    let global_agents = home._home.path().join("agents");
    write_profile(
        &project_agents,
        "socket-profile",
        "SOCKET_ORIGINAL_SELECTION_72943",
    );
    write_profile(
        &project_agents,
        "replacement",
        "SOCKET_FORBIDDEN_REPLACEMENT_81623",
    );
    for name in ["empty-profile", "yaml-profile"] {
        write_profile(
            &global_agents,
            name,
            "SOCKET_FORBIDDEN_GLOBAL_FALLBACK_28519",
        );
    }
    write_profile(&project_agents, "empty-profile", " \n\t");
    write_profile(
        &project_agents,
        "yaml-profile",
        "---\nname: [unterminated\n---\nSOCKET_FORBIDDEN_YAML_47831",
    );
    let fixture = SystemPromptSocketFixture::new();

    for name in [
        "missing-profile-93871",
        "../replacement",
        "off",
        "empty-profile",
        "yaml-profile",
    ] {
        let mut invalid = ProfileClient::connect(&fixture);
        let before = fixture.captured.lock().unwrap().len();
        invalid.send(json!({"type":"subscribe", "id":201, "working_dir":project.path(), "agent_profile_name":name})).await;
        invalid.error(201).await;
        assert_eq!(
            fixture.captured.lock().unwrap().len(),
            before,
            "invalid selection must not invoke inference"
        );
        // Recover on the same socket without a selection. A malformed project
        // file must not silently fall back to its valid global namesake.
        invalid
            .send(json!({"type":"subscribe", "id":202, "working_dir":project.path()}))
            .await;
        invalid.done(202).await;
        let session_id = invalid.session_id(203).await;
        let prompt = invalid.message_prompt(&fixture, 204).await;
        assert!(prompt.contains("You are Jcode."));
        assert!(!prompt.contains("SOCKET_FORBIDDEN_GLOBAL_FALLBACK_28519"));
        assert!(!prompt.contains("SOCKET_FORBIDDEN_REPLACEMENT_81623"));
        assert!(!prompt.contains("SOCKET_FORBIDDEN_YAML_47831"));
        assert!(
            crate::session::Session::load(&session_id)
                .unwrap()
                .agent_profile
                .is_none()
        );
        invalid.close().await;
    }

    let mut owner = ProfileClient::connect(&fixture);
    owner.send(json!({"type":"subscribe", "id":301, "working_dir":project.path(), "agent_profile_name":"socket-profile"})).await;
    owner.done(301).await;
    let parent_id = owner.session_id(302).await;
    owner.send(json!({"type":"subscribe", "id":303, "working_dir":project.path(), "agent_profile_name":"replacement"})).await;
    assert!(owner.error(303).await.contains("creating a new session"));
    assert_saved_profile(&parent_id, "SOCKET_ORIGINAL_SELECTION_72943");
    let after_repeat = owner.message_prompt(&fixture, 304).await;
    assert!(after_repeat.contains("SOCKET_ORIGINAL_SELECTION_72943"));
    assert!(!after_repeat.contains("SOCKET_FORBIDDEN_REPLACEMENT_81623"));

    let mut attaching = ProfileClient::connect(&fixture);
    attaching.send(json!({"type":"subscribe", "id":305, "working_dir":project.path(), "target_session_id":parent_id, "agent_profile_name":"replacement"})).await;
    assert!(
        attaching
            .error(305)
            .await
            .contains("creating a new session")
    );
    assert_saved_profile(&parent_id, "SOCKET_ORIGINAL_SELECTION_72943");
    owner.close().await;
    attaching.send(json!({"type":"subscribe", "id":306, "working_dir":project.path(), "target_session_id":parent_id})).await;
    attaching.done(306).await;
    assert_eq!(attaching.session_id(307).await, parent_id);
    let after_attach = attaching.message_prompt(&fixture, 308).await;
    assert!(after_attach.contains("SOCKET_ORIGINAL_SELECTION_72943"));
    assert!(!after_attach.contains("SOCKET_FORBIDDEN_REPLACEMENT_81623"));
    attaching.close().await;
}

#[tokio::test]
async fn agent_profile_socket_registered_active_turn_rejects_mutations_with_unlocked_agent() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let project = tempfile::TempDir::new().unwrap();
    let agents = project.path().join(".jcode/agents");
    let selected_path = write_profile(&agents, "socket-profile", "SOCKET_BUSY_ORIGINAL_57329");
    write_profile(
        &agents,
        "replacement",
        "SOCKET_BUSY_REPLACEMENT_FORBIDDEN_81439",
    );
    let fixture = SystemPromptSocketFixture::new();
    let mut client = ProfileClient::connect(&fixture);
    client.send(json!({"type":"subscribe", "id":401, "working_dir":project.path(), "agent_profile_name":"socket-profile"})).await;
    client.done(401).await;
    let session_id = client.session_id(402).await;
    assert_saved_profile(&session_id, "SOCKET_BUSY_ORIGINAL_57329");
    std::fs::write(selected_path, "SOCKET_BUSY_RELOAD_FORBIDDEN_29683").unwrap();

    // Model an autonomous/other-owner turn during a gap where it has released
    // the Agent mutex. The public socket must honor the registered turn lease,
    // not mistake an available mutex for an idle session.
    let agent = fixture
        .sessions
        .read()
        .await
        .get(&session_id)
        .unwrap()
        .clone();
    let active_turn =
        crate::turn_cancel_registry::register_active_turn(&session_id, InterruptSignal::new());
    for (id, args) in [
        (403, vec!["replacement"]),
        (404, vec!["off"]),
        (405, vec!["reload"]),
        (407, vec!["--select", "replacement", "[]"]),
        (408, vec!["--sources", "[]"]),
    ] {
        assert!(
            agent.try_lock().is_ok(),
            "regression requires an unlocked Agent"
        );
        client
            .send(json!({"type":"runtime_command", "id":id, "command":"agent", "args":args}))
            .await;
        let error = client.error(id).await;
        assert!(
            error.to_ascii_lowercase().contains("busy"),
            "expected busy rejection, got: {error}"
        );
        assert_saved_profile(&session_id, "SOCKET_BUSY_ORIGINAL_57329");
        assert!(
            fixture.captured.lock().unwrap().is_empty(),
            "rejected mutation must not invoke the provider"
        );
        assert!(agent.try_lock().is_ok());
    }
    drop(active_turn);
    let prompt = client.message_prompt(&fixture, 406).await;
    assert!(prompt.contains("You are Jcode."));
    assert!(prompt.contains("SOCKET_BUSY_ORIGINAL_57329"));
    assert!(!prompt.contains("SOCKET_BUSY_REPLACEMENT_FORBIDDEN_81439"));
    assert!(!prompt.contains("SOCKET_BUSY_RELOAD_FORBIDDEN_29683"));
    client.close().await;
}
