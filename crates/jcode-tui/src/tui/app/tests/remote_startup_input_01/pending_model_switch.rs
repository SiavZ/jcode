// Purpose: Check deferred prompts, failure guidance and empty catalog fallback.
// Invariants: Keep attachments with deferred input and restore the draft on failure without early submission.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/pending_model_switch.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: tokio [test]
use super::*;

#[test]
fn second_held_prompt_stays_a_draft_and_keeps_the_first() {
    for model_switch in [true, false] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_model_switch_in_flight = model_switch;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut remote = rt.block_on(async { crate::tui::backend::RemoteConnection::dummy() });

        for text in ["first", "second"] {
            rt.block_on(crate::tui::app::remote::submit_prepared_remote_input(
                &mut app,
                &mut remote,
                crate::tui::app::input::PreparedInput {
                    image_markers: Default::default(),
                    routing_input: None,
                    pasted_contents: Vec::new(),
                    raw_input: text.to_string(),
                    expanded: text.to_string(),
                    images: Vec::new(),
                },
            ))
            .unwrap();
        }

        let held = if model_switch {
            app.pending_prompt_after_model_switch.as_ref()
        } else {
            app.pending_prompt_before_history.as_ref()
        };
        assert_eq!(held.unwrap().raw_input, "first");
        assert_eq!(app.input, "second");
    }
}

#[test]
fn test_remote_model_switch_failure_shows_actionable_guidance() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
            route_selection: None,
            context_window: None,
            id: 7,
            model: "claude-opus-4.6".to_string(),
            provider_name: Some("Copilot".to_string()),
            error: Some("credentials expired".to_string()),
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: None,
            reasoning_effort: None,
        },
        &mut remote,
    );

    assert_eq!(app.status_notice(), Some("Model switch failed".to_string()));

    let last = app.display_messages.last().expect("display message");
    assert_eq!(last.role, "error");
    assert!(last.content.contains("credentials expired"));
    assert!(last.content.contains("/model"));
    assert!(last.content.contains("/login"));
    assert!(last.content.contains("reconnect"));
}

#[test]
fn test_remote_prompt_defers_while_model_switch_is_in_flight() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut remote = rt.block_on(async { crate::tui::backend::RemoteConnection::dummy() });

    app.is_remote = true;
    app.remote_model_switch_in_flight = true;

    rt.block_on(crate::tui::app::remote::submit_prepared_remote_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: "hello after model switch".to_string(),
            expanded: "hello after model switch".to_string(),
            images: vec![("image/png".to_string(), "abc123".to_string())],
        },
    ))
    .expect("queued prompt should not try to send while model switch is pending");

    assert!(!app.is_processing);
    assert_eq!(
        app.status_notice(),
        Some("Prompt queued until model switch completes".to_string())
    );
    let queued = app
        .pending_prompt_after_model_switch
        .as_ref()
        .expect("prompt should be deferred until ModelChanged arrives");
    assert_eq!(queued.raw_input, "hello after model switch");
    assert_eq!(queued.images.len(), 1);
    assert!(
        app.display_messages
            .iter()
            .all(|message| message.role != "user")
    );
}

#[test]
fn test_remote_prompt_defers_while_post_login_model_setup_is_pending() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut remote = rt.block_on(async { crate::tui::backend::RemoteConnection::dummy() });

    app.is_remote = true;
    app.auth_catalog_refresh_pending = true;

    rt.block_on(crate::tui::app::remote::submit_prepared_remote_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: "review my project".to_string(),
            expanded: "review my project".to_string(),
            images: Vec::new(),
        },
    ))
    .expect("post-login prompt should queue until the final model snapshot");

    assert!(!app.is_processing);
    assert_eq!(
        app.status_notice(),
        Some("Prompt queued until model setup completes".to_string())
    );
    assert_eq!(
        app.pending_prompt_after_model_switch
            .as_ref()
            .map(|prepared| prepared.raw_input.as_str()),
        Some("review my project")
    );
    assert!(
        app.display_messages
            .iter()
            .all(|message| message.role != "user")
    );
}

#[test]
fn test_remote_model_switch_failure_restores_deferred_prompt() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_model_switch_in_flight = true;
    app.pending_prompt_after_model_switch = Some(crate::tui::app::input::PreparedInput {
        image_markers: Default::default(),
        routing_input: None,
        pasted_contents: Vec::new(),
        raw_input: "please use the selected model".to_string(),
        expanded: "please use the selected model".to_string(),
        images: vec![("image/jpeg".to_string(), "def456".to_string())],
    });

    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
            route_selection: None,
            context_window: None,
            id: 8,
            model: "Qwen/Qwen3-32B-TEE".to_string(),
            provider_name: Some("Chutes".to_string()),
            error: Some("model switch failed".to_string()),
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: None,
            reasoning_effort: None,
        },
        &mut remote,
    );

    assert!(!app.remote_model_switch_in_flight);
    assert!(app.pending_prompt_after_model_switch.is_none());
    assert_eq!(app.input, "please use the selected model [image 1]");
    assert_eq!(app.cursor_pos, app.input.len());
    assert_eq!(app.pending_images.len(), 1);
    assert_eq!(app.status_notice(), Some("Model switch failed".to_string()));
}

#[test]
fn test_model_picker_remote_falls_back_to_current_model_when_catalog_empty() {
    // Temp home: an empty remote catalog triggers hydration of the persisted
    // remote catalog cache, so a shared test home would replace the fallback
    // entry with whatever routes another test cached.
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openrouter".to_string());
        app.remote_provider_model = Some("anthropic/claude-sonnet-4".to_string());
        app.remote_available_entries.clear();
        app.remote_model_options.clear();

        app.open_model_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should open with current-model fallback");

        assert_eq!(picker.entries.len(), 1);
        assert_eq!(picker.entries[0].name, "anthropic/claude-sonnet-4");
        assert_eq!(picker.entries[0].options.len(), 1);
        assert_eq!(picker.entries[0].options[0].provider, "openrouter");
        assert_eq!(picker.entries[0].options[0].api_method, "current");
        assert!(picker.entries[0].options[0].available);
    });
}

/// The daemon lifts a lost tool approval only for a prompt a person typed.
#[test]
fn only_typed_prompts_are_sent_as_typed() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut app = create_test_app();
    app.is_remote = true;
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let mut peer = BufReader::new(remote.take_dummy_peer().unwrap());
        remote.mark_history_loaded();
        let typed = |text: &str| crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: text.to_string(),
            expanded: text.to_string(),
            images: Vec::new(),
        };
        let mut sent = Vec::new();
        for case in ["enter", "queue", "loop", "resend"] {
            app.is_processing = false;
            match case {
                "enter" => {
                    let prompt = typed("**Background task** `ab12` failed. Why?");
                    crate::tui::app::remote::submit_typed_remote_input(
                        &mut app,
                        &mut remote,
                        prompt,
                    )
                    .await
                    .unwrap();
                }
                "queue" => {
                    app.queued_messages.push("automatic".into());
                    crate::tui::app::input::stage_queued_input(&mut app, typed("go on"));
                }
                "loop" => app.queued_messages.push("automatic".into()),
                _ => {
                    crate::tui::app::remote::begin_remote_send(
                        &mut app,
                        &mut remote,
                        "go on".into(),
                        vec![],
                        false,
                        None,
                        true,
                        1,
                    )
                    .await
                    .unwrap();
                }
            }
            if !app.queued_messages.is_empty() {
                crate::tui::app::remote::process_remote_followups(&mut app, &mut remote).await;
            }
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(5), peer.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let crate::protocol::Request::Message { content, typed, .. } =
                serde_json::from_str(&line).unwrap()
            else {
                panic!("expected a prompt, got {line}");
            };
            sent.push((content, typed));
        }
        assert_eq!(
            sent.iter().map(|sent| sent.1).collect::<Vec<_>>(),
            [Some(true), Some(true), None, Some(false)],
            "{sent:?}"
        );
        assert!(app.typed_prompts.is_empty());
    });
}
