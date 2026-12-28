// Purpose: Exercise end-of-turn scheduling, review prompts, judge ancestry and shared picker fixtures.
// Invariants: Keep hidden messages separate from user input and target the original session for automatic judging.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/prompts.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/detailed_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/pending_model_switch.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_catalog_updates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_catalog_updates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01_additional_tests.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
#[test]
fn test_finish_turn_without_followup_clears_visible_turn_started() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.visible_turn_started = Some(Instant::now() - Duration::from_secs(15));

    super::local::finish_turn(&mut app);

    assert!(app.visible_turn_started.is_none());
}

#[test]
fn test_finish_turn_does_not_duplicate_existing_poke_followup() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Keep going".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.queued_messages.push("existing poke".to_string());
        super::local::finish_turn(&mut app);

        assert_eq!(app.queued_messages(), &["existing poke"]);
    });
}

#[test]
fn feedback_roles_inherit_even_with_local_oauth() {
    with_temp_jcode_home(|| {
        let auth_path = crate::storage::jcode_dir()
            .expect("jcode dir")
            .join("openai-auth.json");
        std::fs::write(
            &auth_path,
            serde_json::json!({
                "openai_accounts": [
                    {
                        "label": "openai-1",
                        "access_token": "at_test",
                        "refresh_token": "rt_test",
                        "account_id": "acct_test"
                    }
                ],
                "active_openai_account": "openai-1"
            })
            .to_string(),
        )
        .expect("write auth file");

        let mut app = create_test_app();
        assert_eq!(
            super::commands::current_review_model_override(&app),
            (None, None)
        );
        assert_eq!(
            super::commands::current_judge_model_override(&app),
            (None, None)
        );
        app.session
            .set_agent_model_override("judge", Some("claude-api:chosen".into()))
            .unwrap();
        assert_eq!(
            super::commands::current_judge_model_override(&app),
            (Some("claude-api:chosen".into()), None)
        );
        assert_eq!(
            super::commands::current_review_model_override(&app),
            (None, None)
        );
    });
}

#[test]
fn test_pending_remote_dispatch_counts_as_processing_for_tui_state() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.pending_queued_dispatch = true;

    assert!(app.is_processing());
    assert!(crate::tui::TuiState::is_processing(&app));
    assert!(matches!(
        crate::tui::TuiState::status(&app),
        ProcessingStatus::Sending
    ));
}

#[test]
fn test_startup_message_restore_uses_hidden_system_queue() {
    with_temp_jcode_home(|| {
        let session_id = "startup-hidden-queue-test";
        super::App::save_startup_message_for_session(
            session_id,
            "internal startup prompt".to_string(),
        );

        let restored = super::App::restore_input_for_reload(session_id)
            .expect("startup message should restore");
        assert!(restored.queued_messages.is_empty());
        assert_eq!(
            restored.hidden_queued_system_messages,
            vec!["internal startup prompt".to_string()]
        );
    });
}

#[test]
fn test_review_and_judge_startup_prompts_are_analysis_only() {
    let prompts = [
        super::commands::build_autoreview_startup_message("session_parent"),
        super::commands::build_review_startup_message("session_parent"),
        super::commands::build_autojudge_startup_message("session_parent"),
        super::commands::build_judge_startup_message("session_parent"),
    ];

    for prompt in prompts {
        assert!(prompt.contains("analysis-only"));
        assert!(prompt.contains("Do not do the work yourself"));
        assert!(prompt.contains("Do not modify files or repo state"));
        assert!(prompt.contains("send exactly one DM"));
        assert!(prompt.contains("Do not continue implementation"));
    }
}

#[test]
fn test_autojudge_prompt_is_continue_or_stop_manager() {
    let prompt = super::commands::build_autojudge_startup_message("session_parent");

    assert!(prompt.contains("act like a strong completion manager/reviewer"));
    assert!(prompt.contains("tell it exactly what to do next"));
    assert!(prompt.contains("Default to `CONTINUE:` unless you are genuinely convinced"));
    assert!(prompt.contains("Start with either `CONTINUE:` or `STOP:`"));
    assert!(prompt.contains("Address the DM to the parent agent, not to the user"));
}

#[test]
fn test_judge_startup_prompts_describe_visible_mirror_context() {
    let prompts = [
        super::commands::build_autojudge_startup_message("session_parent"),
        super::commands::build_judge_startup_message("session_parent"),
    ];

    for prompt in prompts {
        assert!(prompt.contains("user-visible mirror of the parent conversation"));
        assert!(prompt.contains("shallow summaries of visible tool calls"));
        assert!(prompt.contains("omits deep tool-result details"));
    }
}

#[test]
fn test_prepare_review_spawned_session_uses_visible_transcript_for_judge_sessions() {
    with_temp_jcode_home(|| {
        for title in ["judge", "autojudge"] {
            let parent_id = format!("parent_{title}_visible_context");
            let child_id = format!("child_{title}_visible_context");
            let tool_id = format!("tool_{title}_visible_context");

            let mut parent = crate::session::Session::create_with_id(
                parent_id.clone(),
                None,
                Some("parent".to_string()),
            );
            parent.add_message(
                Role::User,
                vec![ContentBlock::Text {
                    text: "please review what happened".to_string(),
                    cache_control: None,
                }],
            );
            parent.add_message(
                Role::Assistant,
                vec![
                    ContentBlock::Text {
                        text: "I inspected the repo.".to_string(),
                        cache_control: None,
                    },
                    ContentBlock::ToolUse {
                        id: tool_id.clone(),
                        name: "bash".to_string(),
                        input: serde_json::json!({"command": "git diff --stat"}),
                        thought_signature: None,
                    },
                ],
            );
            parent.add_message(
                Role::User,
                vec![ContentBlock::ToolResult {
                    tool_use_id: tool_id.clone(),
                    content: "SECRET_TOOL_OUTPUT_SHOULD_NOT_APPEAR".to_string(),
                    is_error: None,
                }],
            );
            parent.add_message(
                Role::Assistant,
                vec![
                    ContentBlock::Reasoning {
                        text: "hidden reasoning should never leak".to_string(),
                    },
                    ContentBlock::Text {
                        text: "Final visible answer.".to_string(),
                        cache_control: None,
                    },
                ],
            );
            parent.save().expect("save parent session");

            let mut child = crate::session::Session::create_with_id(
                child_id.clone(),
                Some(parent_id.clone()),
                Some(title.to_string()),
            );
            child.replace_messages(parent.messages.clone());
            child.compaction = Some(
                crate::session::StoredCompactionState {
                    summary_text: "stale compaction".to_string(),
                    openai_encrypted_content: None,
                    covers_up_to_turn: 1,
                    original_turn_count: 1,
                    compacted_count: 1,
                }
                .into(),
            );
            child.save().expect("save child session");

            super::commands::prepare_review_spawned_session(
                &child_id,
                super::commands::build_judge_startup_message(&parent_id),
                None,
                None,
                Some(title.to_string()),
                Some(parent_id.clone()),
            );

            let prepared = crate::session::Session::load(&child_id).expect("reload child session");
            let transcript = prepared
                .messages
                .iter()
                .flat_map(|msg| msg.content.iter())
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n");

            assert!(transcript.contains("please review what happened"));
            assert!(transcript.contains("I inspected the repo."));
            assert!(transcript.contains("Final visible answer."));
            assert!(transcript.contains("Visible tool call"));
            assert!(transcript.contains("git diff --stat"));
            assert!(!transcript.contains("SECRET_TOOL_OUTPUT_SHOULD_NOT_APPEAR"));
            assert!(!transcript.contains("hidden reasoning should never leak"));
            assert_eq!(prepared.parent_id.as_deref(), Some(parent_id.as_str()));
            assert!(prepared.compaction.is_none());
        }
    });
}

#[test]
fn test_queue_autojudge_remote_targets_original_non_judge_session() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;

        let mut root = crate::session::Session::create(None, Some("task".to_string()));
        root.save().expect("save root session");

        let mut review =
            crate::session::Session::create(Some(root.id.clone()), Some("review".to_string()));
        review.save().expect("save review session");

        let mut judge =
            crate::session::Session::create(Some(review.id.clone()), Some("judge".to_string()));
        judge.save().expect("save judge session");

        app.session = judge.clone();
        app.remote_session_id = Some(judge.id.clone());
        app.autojudge_enabled = true;

        super::commands::queue_autojudge_remote(&mut app);

        assert_eq!(
            app.pending_split_parent_session_id.as_deref(),
            Some(root.id.as_str())
        );
        let startup = app
            .pending_split_startup_message
            .as_deref()
            .expect("autojudge startup message");
        assert!(startup.contains(root.id.as_str()));
        assert!(!startup.contains(review.id.as_str()));
        assert!(!startup.contains(judge.id.as_str()));
    });
}

#[path = "spawn_restoration.rs"]
mod spawn_restoration;

fn configure_test_remote_models_with_copilot(app: &mut App) {
    app.is_remote = true;
    app.remote_provider_model = Some("claude-sonnet-4".to_string());
    app.remote_available_entries = vec![
        "claude-sonnet-4-6".to_string(),
        "gpt-5.3-codex".to_string(),
        "claude-opus-4.6".to_string(),
        "gemini-3-pro-preview".to_string(),
        "grok-code-fast-1".to_string(),
    ];
}

fn configure_test_remote_models_with_cursor(app: &mut App) {
    app.is_remote = true;
    app.remote_provider_name = Some("cursor".to_string());
    app.remote_provider_model = Some("composer-1.5".to_string());
    app.remote_available_entries = vec![
        "composer-2-fast".to_string(),
        "composer-2".to_string(),
        "composer-1.5".to_string(),
    ];
    app.remote_model_options = app
        .remote_available_entries
        .iter()
        .cloned()
        .map(|model| crate::provider::ModelRoute {
            catalog_metadata: None,
            model,
            provider: "Cursor".to_string(),
            api_method: "cursor".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        })
        .collect();
}

#[path = "picker_catalog_updates.rs"]
mod picker_catalog_updates;

#[path = "pending_model_switch.rs"]
mod pending_model_switch;

include!("detailed_catalog.rs");

#[path = "part_01_additional_tests.rs"]
mod additional_test_pending_split_launch_shows_processing_status_in_ui;
