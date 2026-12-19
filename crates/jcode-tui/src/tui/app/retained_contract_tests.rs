// Purpose: Exercise complete draft recovery, request ownership and remote account and model changes.
// Invariants: Preserve newer composer edits and reject stale session replies and changed skill expansions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Protect retained draft, navigation, and command ownership contracts.
use super::*;
use crate::protocol::ServerEvent;
use crate::tui::backend;

fn draft_app() -> (App, input::PreparedInput) {
    let mut app = tests::create_test_app();
    app.is_remote = true;
    app.input = "literal [image 1] ".into();
    let paste = "a long pasted body\n".repeat(20);
    app.cursor_pos = app.input.len();
    app.handle_paste(paste);
    app.pending_images
        .push(("image/png".into(), "test-image".into()));
    app.ensure_input_image_markers();
    let draft = input::take_prepared_input(&mut app);
    (app, draft)
}

fn hold(app: &mut App, draft: input::PreparedInput) {
    app.current_message_id = Some(12);
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: draft.expanded.clone(),
        images: draft.images.clone(),
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 1,
        overload_attempts: 0,
        retry_at: None,
    });
    app.last_submitted_draft = Some((Some(12), draft));
}

#[test]
fn retained_complete_draft_restores_after_hold_without_claiming_literal_markers() {
    let (mut app, draft) = draft_app();
    let wire = draft.expanded.clone();
    let raw = draft.raw_input.clone();
    let images = draft.images.clone();
    hold(&mut app, draft);
    app.hold_current_remote_request();
    assert!(app.retained_remote_draft().is_some());
    app.restore_terminal_remote_retry_input();
    assert_eq!(app.input, raw);
    assert_eq!(app.pending_images, images);
    assert_eq!(input::take_prepared_input(&mut app).expanded, wire);
}

#[test]
fn retained_complete_draft_keeps_newer_composer_and_recovers_old_draft_with_undo() {
    let (mut app, draft) = draft_app();
    let raw = draft.raw_input.clone();
    let images = draft.images.clone();
    hold(&mut app, draft);
    app.input = "new draft".into();
    app.pending_images
        .push(("image/png".into(), "new-image".into()));
    app.ensure_input_image_markers();
    let newer = app.input.clone();
    app.restore_terminal_remote_retry_input();
    assert_eq!(app.input, newer);
    assert_eq!(app.pending_images[0].1, "new-image");
    app.undo_input_change();
    assert_eq!(app.input, raw);
    assert_eq!(app.pending_images, images);
    assert_eq!(app.pasted_contents.len(), 1);
}

#[test]
fn retained_reload_metadata_preserves_raw_routing_and_paste_ownership() {
    let (_, mut draft) = draft_app();
    draft.routing_input = Some("/old skill original prompt".into());
    let value = serde_json::json!({"last_submitted_draft": draft});
    let decoded = App::decode_retained_draft(&value).expect("saved draft");
    assert_eq!(decoded.routing_input(), "/old skill original prompt");
    assert_eq!(decoded.images, draft.images);
    assert_eq!(decoded.image_markers, draft.image_markers);
    assert_eq!(decoded.pasted_contents, draft.pasted_contents);
}

#[test]
fn retained_changed_skill_stops_replay_and_recovers_complete_draft() {
    let (mut app, mut draft) = draft_app();
    draft.routing_input = Some("/missing-retained-skill prompt".into());
    draft.expanded = "prompt".into();
    let raw = draft.raw_input.clone();
    hold(&mut app, draft);
    assert!(!app.restore_remote_replay_skill());
    assert_eq!(app.input, raw);
    assert_eq!(app.pending_images.len(), 1);
    assert!(app.rate_limit_pending_message.is_none());
    assert!(!app.submit_input_on_startup);
}

#[test]
fn retained_switch_errors_and_histories_must_match_the_pending_request() {
    let mut app = tests::create_test_app();
    app.is_remote = true;
    app.set_remote_prompt_history_session("source");
    app.suspend_prompt_history_for_request(40, Some("target"), true);
    assert!(!app.prompt_history_switch_accepts("source", Some(39)));
    assert!(!app.fail_prompt_history_switch(39));
    assert!(app.prompt_history_scope.switch_pending);
    assert!(app.fail_prompt_history_switch(40));
    assert!(!app.prompt_history_scope.switch_pending);
    app.suspend_prompt_history_for_request(42, Some("target"), true);
    assert!(app.prompt_history_switch_accepts("target", Some(42)));
    app.set_remote_prompt_history_session("target");
    assert!(!app.prompt_history_switch_accepts("source", Some(40)));
}

#[test]
fn retained_partial_agent_history_updates_present_settings_and_preserves_absent_settings() {
    let mut app = tests::create_test_app();
    app.session.subagent_model = Some("old".into());
    app.apply_history_agent_settings(
        false,
        None,
        [("review".into(), "future:model".into())].into(),
        Some(true),
        None,
    );
    assert_eq!(app.session.subagent_model.as_deref(), Some("old"));
    assert_eq!(app.session.agent_model_overrides["review"], "future:model");
    assert!(app.autoreview_enabled);
    app.apply_history_agent_settings(true, None, Default::default(), None, None);
    assert!(app.session.subagent_model.is_none());
    assert!(app.session.agent_model_overrides.is_empty());
}

#[test]
fn retained_dialog_commands_return_consumed_attachments_to_the_composer() {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = runtime.enter();
    for command in ["/plugin", "/tasks", "/mcp", "/agents"] {
        let (mut app, mut draft) = draft_app();
        draft.routing_input = Some(command.into());
        let raw = draft.raw_input.clone();
        let mut remote = backend::RemoteConnection::dummy();
        runtime
            .block_on(remote::submit_remote_slash_input(
                &mut app,
                &mut remote,
                draft,
            ))
            .expect("recover consumed command");
        assert_eq!(app.input, raw);
        assert_eq!(app.pending_images.len(), 1);
        assert_eq!(app.pasted_contents.len(), 1);
        assert!(app.dialog.is_none());
    }
}

#[test]
fn retained_scoped_usage_error_carries_the_recovery_cursor_into_its_hold() {
    let (mut app, draft) = draft_app();
    hold(&mut app, draft);
    app.remote_provider_name = Some("openai".into());
    app.remote_provider_oauth_account_label = Some("held-account".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    let identity = crate::protocol::TurnIdentity {
        runtime_generation: "retained-daemon".into(),
        turn_id: 1,
    };
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = runtime.enter();
    let mut remote = backend::RemoteConnection::dummy();
    app.handle_server_event(
        ServerEvent::TurnStarted {
            identity: identity.clone(),
        },
        &mut remote,
    );
    let resets_at = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    app.handle_server_event(
        ServerEvent::TurnEvent {
            identity,
            usage_recovery: Some(crate::protocol::UsageRecoveryCursor {
                daemon: "retained-daemon".into(),
                sequence: 10,
            }),
            event: Box::new(ServerEvent::Error {
                id: 12,
                message: format!("Usage limit reached: {{\"resets_at\":\"{resets_at}\"}}"),
                retry_after_secs: Some(1),
                server_resumes: false,
            }),
        },
        &mut remote,
    );
    assert!(app.usage_reset.remote_limit_wait.is_some());
    assert!(
        app.rate_limit_reset
            .unwrap()
            .saturating_duration_since(Instant::now())
            > Duration::from_secs(3500)
    );
    assert!(!app.is_processing);
    assert!(
        app.last_submitted_draft
            .as_ref()
            .is_some_and(|(id, _)| id.is_none())
    );
}

#[test]
fn retained_ssh_agent_model_catalog_refresh_preserves_role_and_filter() {
    const CHILD: &str = "JCODE_RETAINED_SSH_MODEL_TEST";
    if jcode_env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().expect("isolated home");
        let output = jcode_env::command(std::env::current_exe().expect("test executable"))
            .args(["--exact", "tui::app::retained_contract_tests::retained_ssh_agent_model_catalog_refresh_preserves_role_and_filter", "--nocapture"])
            .env(CHILD, "1").env("JCODE_SSH_REMOTE", "retained-test-host")
            .env("JCODE_HOME", dir.path()).env("JCODE_TEST_SESSION", "1")
            .output().expect("isolated SSH check");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "isolated SSH check did not pass: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let mut app = tests::create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("openai".into());
    app.remote_provider_model = Some("gpt-retained-future-2099".into());
    let route = |model: &str| crate::provider::ModelRoute {
        catalog_metadata: None,
        model: model.into(),
        provider: "OpenAI API".into(),
        api_method: "openai-api-key".into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    };
    app.remote_model_options = vec![route("gpt-retained-future-2099")];
    let mut local_session = Session::create_with_id(app.session.id.clone(), None, None);
    local_session
        .set_agent_model_override("review", Some("local-only:model".into()))
        .expect("local collision fixture");
    app.session.agent_model_overrides.insert(
        "review".into(),
        "openai-api:gpt-retained-future-2099".into(),
    );
    app.open_agent_model_picker(crate::tui::AgentModelTarget::Review);
    for _ in 0..100 {
        if app.pending_model_picker_load.is_none() {
            break;
        }
        app.poll_model_picker_load();
        std::thread::sleep(Duration::from_millis(5));
    }
    let picker = app
        .inline_interactive_state
        .as_mut()
        .expect("agent model picker");
    assert!(
        !picker
            .entries
            .iter()
            .any(|entry| entry.name == "local-only:model"),
        "an SSH session must not read a same-ID local sidecar"
    );
    picker.filter = "retained-future".into();
    app.remote_model_options
        .push(route("gpt-retained-future-2100"));
    app.invalidate_model_picker_cache();
    app.refresh_open_model_picker_after_catalog_update();
    for _ in 0..100 {
        if app.pending_model_picker_load.is_none() {
            break;
        }
        app.poll_model_picker_load();
        std::thread::sleep(Duration::from_millis(5));
    }
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("agent model picker after refresh");
    assert_eq!(picker.filter, "retained-future");
    assert!(
        picker
            .entries
            .iter()
            .any(|entry| entry.name == "gpt-retained-future-2100")
    );
    assert!(picker.entries.iter().all(|entry| matches!(
        entry.action,
        crate::tui::PickerAction::AgentModelChoice {
            target: crate::tui::AgentModelTarget::Review,
            ..
        }
    )));
}
