// Purpose: Inspect aliases, hidden commands, project skills, contextual help, account clearing and goal completions.
// Invariants: Expose registered public commands, preserve input on lookup failure and isolate persistent changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/goal.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_session.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_registered_command_suggestions_include_aliases_and_hide_secret_commands() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/");
    let commands: Vec<&str> = suggestions.iter().map(|(cmd, _)| cmd.as_str()).collect();

    assert_eq!(commands.iter().filter(|cmd| **cmd == "/cancel").count(), 1);
    assert!(commands.contains(&"/models"));
    assert!(commands.contains(&"/sessions"));
    assert!(commands.contains(&"/dictation"));
    assert!(commands.contains(&"/feedback"));
    assert!(commands.contains(&"/plan"));
    assert!(!commands.contains(&"/z"));
    assert!(!commands.contains(&"/zz"));
    assert!(!commands.contains(&"/zzz"));
}

#[test]
fn test_cancel_command_is_available_for_prefix_autocomplete() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/can");

    assert!(suggestions.iter().any(|(cmd, help)| {
        cmd == "/cancel" && *help == "Cancel the current prompt or operation"
    }));
}

#[test]
fn test_auth_doctor_command_suggestion_is_not_shadowed_by_provider_suggestions() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/auth d");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/auth doctor"));
}

#[test]
fn test_top_level_command_suggestions_include_config_and_subscription() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/con");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/config"));
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/context"));

    let suggestions = app.get_suggestions_for("/ali");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/alignment"));

    let suggestions = app.get_suggestions_for("/sub");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/subscription"));
}

#[test]
fn test_top_level_command_suggestions_include_project_local_skills() {
    let mut app = create_test_app();

    // Hermetic project-local skill: the suggestion list must surface skills
    // found under <working_dir>/.jcode/skills, independent of the skills
    // installed on the machine running the tests.
    let temp = tempfile::tempdir().expect("tempdir");
    let skill_dir = temp
        .path()
        .join(".jcode")
        .join("skills")
        .join("optimization");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: optimization\ndescription: Project-local test skill\n---\n# Optimization\n",
    )
    .expect("write SKILL.md");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
    app.refresh_skills_snapshot();

    let suggestions = app.get_suggestions_for("/optim");

    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/optimization"));
}

#[test]
fn test_top_level_command_suggestions_include_catchup_and_back() {
    let app = create_test_app();

    let suggestions = app.get_suggestions_for("/cat");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/catchup"));

    let suggestions = app.get_suggestions_for("/bac");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/back"));

    let suggestions = app.get_suggestions_for("/gi");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/git"));

    let suggestions = app.get_suggestions_for("/comm");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/commit"));

    let suggestions = app.get_suggestions_for("/tran");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/transcript"));
}

#[test]
fn test_top_level_command_suggestions_include_all_non_hidden_commands() {
    let app = create_test_app();

    let suggestions = app.get_suggestions_for("/logo");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/logout"));

    let suggestions = app.get_suggestions_for("/client");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/client-reload"));

    let suggestions = app.get_suggestions_for("/z");
    assert!(!suggestions.iter().any(|(cmd, _)| cmd == "/z"));
    assert!(!suggestions.iter().any(|(cmd, _)| cmd == "/zz"));
}

#[test]
fn test_logout_clear_anthropic_accounts_removes_all_accounts_once() {
    with_temp_jcode_home(|| {
        // `account_store::upsert_account` assigns its own canonical label
        // (`claude-<animal>`) and ignores the requested one for a new account,
        // so capture what it actually returns instead of assuming the request
        // was honoured.
        let mut assigned = Vec::new();
        for index in 1..=3 {
            assigned.push(
                crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
                    record_id: None,
                    label: format!("requested-{index}"),
                    access: format!("access-{index}"),
                    refresh: format!("refresh-{index}"),
                    expires: 100 + index,
                    email: None,
                    subscription_type: None,
                    scopes: Vec::new(),
                })
                .unwrap(),
            );
        }
        let last = assigned
            .last()
            .expect("three accounts were created")
            .clone();
        crate::auth::claude::set_active_account(&last).unwrap();

        let labels: Vec<_> = crate::auth::claude::list_accounts()
            .unwrap()
            .into_iter()
            .map(|account| account.label)
            .collect();
        assert_eq!(labels, assigned);

        assert_eq!(crate::auth::claude::clear_accounts().unwrap(), 3);
        assert!(crate::auth::claude::list_accounts().unwrap().is_empty());
        assert!(crate::auth::claude::active_account_label().is_none());
    });
}

#[test]
fn test_transcript_command_suggestions_include_path_variant() {
    let app = create_test_app();

    let suggestions = app.get_suggestions_for("/transcript p");

    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/transcript path"));
}

#[test]
fn test_help_topic_suggestions_are_contextual() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/help fi");
    assert_eq!(
        suggestions.first().map(|(cmd, _)| cmd.as_str()),
        Some("/help fix")
    );
}

#[test]
fn test_help_topic_suggestions_include_catchup_topics() {
    let app = create_test_app();

    let suggestions = app.get_suggestions_for("/help cat");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/help catchup"));

    let suggestions = app.get_suggestions_for("/help bac");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/help back"));
}

#[test]
fn test_context_command_reports_session_context_snapshot() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.memory_enabled = true;
        app.swarm_enabled = true;
        app.queue_mode = true;
        app.active_skill = Some("debug".to_string());
        app.queued_messages.push("queued follow-up".to_string());
        app.pending_images
            .push(("image/png".to_string(), "abc".to_string()));
        app.side_panel = crate::side_panel::SidePanelSnapshot {
            focus_revision: 0,
            focused_page_id: Some("goals".to_string()),
            pages: vec![crate::side_panel::SidePanelPage {
                id: "goals".to_string(),
                title: "Goals".to_string(),
                file_path: "".to_string(),
                format: crate::side_panel::SidePanelPageFormat::Markdown,
                pdf_data: None,
                source: crate::side_panel::SidePanelPageSource::Managed,
                content: "goal details".to_string(),
                updated_at_ms: 0,
            }],
        };
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "one".to_string(),
                content: "Inspect context summary".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: Some(crate::todo::ConfidenceState::Plausible),
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.input = "/context".to_string();
        app.submit_input();

        let msg = app
            .display_messages()
            .last()
            .expect("missing context report");
        assert_eq!(msg.title.as_deref(), Some("Context"));
        assert!(msg.content.contains("Session Context"));
        assert!(msg.content.contains("Prompt / Context Composition"));
        assert!(msg.content.contains("Compaction"));
        assert!(msg.content.contains("Session State"));
        assert!(msg.content.contains("Todos"));
        assert!(msg.content.contains("Side Panel"));
        assert!(msg.content.contains("Inspect context summary"));
        assert!(msg.content.contains("[pending|high|confidence plausible]"));
        assert!(msg.content.contains("active skill: debug"));
        assert!(msg.content.contains("queue mode: on"));
    });
}

#[test]
fn test_nested_command_suggestions_filter_partial_suffixes() {
    let app = create_test_app();

    let suggestions = app.get_suggestions_for("/config ed");
    assert_eq!(
        suggestions.first().map(|(cmd, _)| cmd.as_str()),
        Some("/config edit")
    );

    let suggestions = app.get_suggestions_for("/alignment ce");
    assert_eq!(
        suggestions.first().map(|(cmd, _)| cmd.as_str()),
        Some("/alignment centered")
    );

    let suggestions = app.get_suggestions_for("/compact mo se");
    assert_eq!(
        suggestions.first().map(|(cmd, _)| cmd.as_str()),
        Some("/compact mode semantic")
    );

    let suggestions = app.get_suggestions_for("/memory st");
    assert_eq!(
        suggestions.first().map(|(cmd, _)| cmd.as_str()),
        Some("/memory status")
    );

    let suggestions = app.get_suggestions_for("/improve st");
    assert!(
        suggestions.iter().any(|(cmd, _)| cmd == "/improve status"),
        "expected /improve status suggestion"
    );

    let suggestions = app.get_suggestions_for("/refactor st");
    assert!(
        suggestions.iter().any(|(cmd, _)| cmd == "/refactor status"),
        "expected /refactor status suggestion"
    );
}

#[test]
fn test_autocomplete_adds_space_for_nested_argument_commands() {
    let mut app = create_test_app();
    app.input = "/goals sh".to_string();
    app.cursor_pos = app.input.len();

    assert!(app.autocomplete());
    assert_eq!(app.input(), "/goals show ");
}

#[test]
fn test_goals_show_suggestions_include_goal_ids() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let project = temp.path().join("repo");
    std::fs::create_dir_all(&project).expect("project dir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let goal = crate::goal::create_goal(
        crate::goal::GoalCreateInput {
            title: "Ship mobile MVP".to_string(),
            scope: crate::goal::GoalScope::Project,
            ..crate::goal::GoalCreateInput::default()
        },
        Some(&project),
    )
    .expect("create goal");

    let mut app = create_test_app();
    app.session.working_dir = Some(project.display().to_string());

    let suggestions = app.get_suggestions_for("/goals show ");
    assert!(
        suggestions
            .iter()
            .any(|(cmd, _)| cmd == &format!("/goals show {}", goal.id))
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn goal_completion_io_failure_keeps_the_input_and_returns_no_candidates() {
    with_temp_jcode_home(|| {
        let root = crate::storage::jcode_dir()
            .expect("test home")
            .join("goals");
        std::fs::create_dir_all(&root).expect("goal parent");
        std::fs::write(root.join("global"), "not a directory").expect("invalid goal fixture");
        let mut app = create_test_app();
        app.input = "/goals show ".into();
        let suggestions = app
            .session_argument_suggestions(&app.input, &app.input)
            .expect("claimed goal completion");
        assert!(suggestions.is_empty());
        assert_eq!(app.input, "/goals show ");
    });
}
