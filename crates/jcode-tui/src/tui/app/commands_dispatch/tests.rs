// Purpose: Test that SSH mode blocks local side effects, keeps presentation and wire commands, and that both entry points share one dispatch table.
// Invariants: SSH environment tests rerun in an isolated child process, and input/submission.rs and remote/disconnected.rs must call dispatch_local_command without their own command chain.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: std [test]
// └── external: tempfile [test]
#[test]
fn ssh_ui_blocks_local_actions_and_preserves_text_and_cancel() {
    if super::ssh_test_runs_in_child("ssh_ui_blocks_local_actions_and_preserves_text_and_cancel") {
        return;
    }
    use crate::tui::app::{input, tests::create_test_app};
    let mut app = create_test_app();
    app.is_remote = true;
    for command in ["/config init", "/logout", "/save test", "/reload"] {
        assert!(super::dispatch_local_command(&mut app, command));
        assert!(
            app.display_messages
                .last()
                .unwrap()
                .content
                .contains("SSH mode")
        );
    }
    for command in ["/login", "/accounts", "/subagent-model"] {
        app.input = command.to_string();
        app.sync_model_picker_preview_from_input();
        assert!(app.inline_interactive_state.is_none(), "{command}");
    }
    app.open_session_picker();
    app.open_active_sessions_picker();
    app.open_catchup_picker();
    app.open_login_picker_inline();
    app.open_agents_picker();
    app.handle_new_terminal_hotkey();
    assert!(app.session_picker_overlay.is_none());
    assert!(app.pending_session_picker_load.is_none());
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("remote agent controls");
    assert!(picker.entries.iter().all(|entry| matches!(
        entry.action,
        crate::tui::PickerAction::AgentTarget(_) | crate::tui::PickerAction::AgentProfiles
    )));
    app.inline_interactive_state = None;
    // The fork hotkey is served by the remote daemon, so it stays usable.
    app.toggle_next_prompt_new_session_routing();
    assert!(app.route_next_prompt_to_new_session);
    app.toggle_next_prompt_new_session_routing();
    assert!(!app.route_next_prompt_to_new_session);

    let image = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    std::fs::write(image.path(), b"local image bytes").unwrap();
    let path = image.path().to_string_lossy().to_string();
    app.input.clear();
    app.cursor_pos = 0;
    input::handle_paste(&mut app, path.clone());
    assert_eq!(app.input, path);
    assert!(app.pending_images.is_empty());
    assert!(input::parse_dropped_paths(&path).is_none());
    assert!(!input::promote_dropped_images(&mut app));

    app.input.clear();
    app.cursor_pos = 0;
    input::insert_input_text(&mut app, "ordinary remote prompt");
    assert_eq!(app.input, "ordinary remote prompt");
    app.is_processing = true;
    app.input = "/cancel".to_string();
    app.submit_input();
    assert!(app.cancel_requested);
    assert!(app.input.is_empty());
}

#[test]
fn ssh_blocks_local_side_effects_but_preserves_wire_commands() {
    for command in [
        "/logout all",
        "/accounts add",
        "/config edit",
        "/permissions",
        "/open /etc/passwd",
        "/save name",
        "/resume",
        "/selfdev status",
        "/reload",
        "/client-reload",
        "/rebuild",
        "/fast default on",
        "/agents",
        "/subagent-model",
        "/transcript path",
        "!cat ~/.ssh/config",
        "/ssh connect host",
        "/fork prompt",
        "/split",
        "/btw question",
        "/transfer",
        "/desktop",
        "/workspace",
        "/workspace split",
        "/poke",
        "/improve plan remote changes",
        "/refactor resume",
        "/review",
        "/subagent investigate",
    ] {
        assert!(super::ssh_unsupported_command(command), "{command}");
    }
    for command in [
        "/account",
        "/accounts openai",
        "/git",
        "/continue",
        "/resumeall",
        "/resume-all",
        "/todos",
        "/todo",
        "/login",
        "hello",
        "explain !commands",
        "/cancel",
        "/model remote-model",
        "/effort high",
        "/server-reload",
        "/compact",
        "/plan investigate",
        "/commit",
        "/merge",
        "/rename title",
        "/fast on",
        "/help",
        "/diff",
        "/login-custom-skill",
        "/configurable-skill",
    ] {
        assert!(!super::ssh_unsupported_command(command), "{command}");
    }
}

/// The bug this module exists to prevent: two hand-copied dispatch chains
/// that drift apart. Both entry points must call this shared table and
/// must not rebuild a chain of their own.
#[test]
fn both_entry_points_use_the_shared_dispatch_table() {
    for (path, source) in [
        (
            "input/submission.rs",
            include_str!("../input/submission.rs"),
        ),
        (
            "remote/disconnected.rs",
            include_str!("../remote/disconnected.rs"),
        ),
    ] {
        assert!(
            source.contains("commands_dispatch::dispatch_local_command"),
            "{path} should dispatch slash commands through the shared table"
        );
        // A local `||`-chain of `handle_*_command` calls is how the two
        // copies drifted before; catching it here keeps the table single.
        let chained = source
            .lines()
            .filter(|line| line.trim_start().starts_with("|| ") && line.contains("_command("))
            .count();
        assert_eq!(
            chained, 0,
            "{path} rebuilds its own slash-command chain; extend \
             dispatch_local_command instead"
        );
    }
}

#[test]
fn ssh_presentation_commands_are_not_blocked_or_prefix_matched() {
    for command in [
        "/keys",
        "/keybindings",
        "/alignment left",
        "/latex unicode",
        "/reasoning off",
        "/thinking full",
        "/thinking-display current",
        "/compact-notifications off",
        "/show-agentgrep-output on",
        "/tool-call-details on",
        "/colors",
        "/color harmony",
        "/todos",
        "/diff inline",
        "/help account",
        "/cls",
        "/clear-view",
        "/version",
        "/changelog",
        "/hotkeys",
        "/subscribe",
        "/hosted",
        "/update-sim reset",
        "/onboarding-preview status",
        "/observe status",
        "/splitview status",
        "/split-view status",
        "/jarvis on",
        "/voice",
        "/dictate",
        "/dictation",
        "/terminal-setup",
        "/debug-visual off",
        "/screenshot-mode off",
        "/screenshot info",
        "/record cancel",
        "/feedback test",
        "/support",
    ] {
        assert!(super::ssh_presentation_command(command), "{command}");
        assert!(!super::ssh_unsupported_command(command), "{command}");
        assert!(!super::ssh_presentation_command(&format!(
            "{}-custom",
            command.split_whitespace().next().unwrap()
        )));
    }
    for command in ["/config edit", "/account", "/model", "/compact", "/git"] {
        assert!(!super::ssh_presentation_command(command), "{command}");
    }
}

#[test]
fn ssh_display_preferences_work_without_remote_or_local_session_operations() {
    if super::ssh_test_runs_in_child(
        "ssh_display_preferences_work_without_remote_or_local_session_operations",
    ) {
        return;
    }
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    for command in [
        "/latex status",
        "/alignment",
        "/thinking-display",
        "/compact-notifications",
        "/show-agentgrep-output",
        "/tool-call-details",
        "/colors export",
        "/diff inline",
        "/update-sim reset",
        "/onboarding-preview off",
        "/observe off",
        "/splitview off",
        "/split-view status",
        "/debug-visual off",
        "/screenshot-mode off",
        "/record cancel",
    ] {
        assert!(
            super::dispatch_local_command(&mut app, command),
            "{command}"
        );
        assert!(
            !app.display_messages
                .last()
                .is_some_and(|message| message.content.contains("unavailable in SSH mode")),
            "{command}"
        );
    }
    assert!(!app.pending_turn);
    assert!(app.session_picker_overlay.is_none());
}

#[test]
fn ssh_clear_view_preserves_session_context() {
    if super::ssh_test_runs_in_child("ssh_clear_view_preserves_session_context") {
        return;
    }
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    app.push_display_message(super::super::DisplayMessage::user("visible remote message"));
    let session_id = app.session.id.clone();
    assert!(super::dispatch_local_command(&mut app, "/cls"));
    assert!(app.display_messages.is_empty());
    assert_eq!(app.session.id, session_id);
    assert!(!app.pending_turn);
    assert!(app.queued_messages.is_empty());
}
