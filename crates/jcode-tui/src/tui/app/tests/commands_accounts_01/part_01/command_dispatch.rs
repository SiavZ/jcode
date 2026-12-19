// Purpose: Check verification prompts, fork aliases and asynchronous repository status replies.
// Invariants: Use a temporary repository and wait for the matching session completion with a timeout.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_dispatch.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/repository_fixtures.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_test_command_queues_layered_verification_prompt() {
    let mut app = create_test_app();
    app.input = "/test browser control is reliable".to_string();
    app.submit_input();

    assert!(app.pending_queued_dispatch);
    let queued = app.queued_messages.last().expect("missing /test prompt");
    assert!(queued.contains("browser control is reliable"));
    assert!(queued.contains("Reproduction-first"));
    assert!(queued.contains("End-to-end/user-flow smoke tests"));
    assert!(queued.contains("Property-based tests"));
    assert!(queued.contains("Static analysis"));
    assert!(queued.contains("fault injection/chaos"));
    assert!(queued.contains("Final proof packet"));
}

#[test]
fn test_btw_command_requires_question() {
    let mut app = create_test_app();
    app.input = "/btw".to_string();
    app.submit_input();

    let msg = app.display_messages().last().expect("missing btw error");
    assert_eq!(msg.role, "error");
    assert!(msg.content.contains("Usage: /btw <question>"));
}

#[test]
fn test_btw_command_forks_session_with_question() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut app = create_test_app();
    app.input = "/btw what did we decide about config?".to_string();
    app.submit_input();

    // Terminal spawning is disabled under cfg(test), so the fork reports the
    // created session with a manual resume hint.
    let msg = app
        .display_messages()
        .last()
        .expect("missing btw fork message");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("created for the next prompt"));
    let session_id = msg
        .content
        .split("jcode --resume ")
        .nth(1)
        .expect("missing resume hint")
        .trim()
        .to_string();
    let restored =
        App::restore_input_for_reload(&session_id).expect("forked session should stage question");
    assert_eq!(restored.input, "what did we decide about config?");
    assert!(restored.submit_on_restore);
    assert!(restored.pending_images.is_empty());

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_fork_command_with_prompt_forks_session() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut app = create_test_app();
    app.input = "/fork try the other approach".to_string();
    app.submit_input();

    let msg = app.display_messages().last().expect("missing fork message");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("created for the next prompt"));
    let session_id = msg
        .content
        .split("jcode --resume ")
        .nth(1)
        .expect("missing resume hint")
        .trim()
        .to_string();
    let restored =
        App::restore_input_for_reload(&session_id).expect("forked session should stage prompt");
    assert_eq!(restored.input, "try the other approach");
    assert!(restored.submit_on_restore);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_fork_command_without_prompt_forks_idle_session() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut app = create_test_app();
    app.input = "/fork".to_string();
    app.submit_input();

    let msg = app.display_messages().last().expect("missing fork message");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("✂ Fork →"));
    let session_id = msg
        .content
        .split("jcode --resume ")
        .nth(1)
        .expect("missing resume hint")
        .trim()
        .to_string();
    assert!(
        App::restore_input_for_reload(&session_id).is_none(),
        "idle fork should not stage a startup submission"
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_split_command_local_is_alias_for_fork() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut app = create_test_app();
    app.input = "/split".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing split message");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("✂ Fork →"));

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_git_command_shows_repo_status_for_working_directory() {
    let repo = create_real_git_repo_fixture();
    std::fs::write(repo.path().join("tracked.txt"), "after\n").expect("update tracked file");

    let mut app = create_test_app();
    app.session.working_dir = Some(repo.path().display().to_string());
    submit_git_command_and_wait_for_response(&mut app);

    let msg = app.display_messages().last().expect("missing git response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/git"));
    assert!(msg.content.contains("tracked.txt"));
}

#[test]
fn test_git_command_works_in_remote_mode_with_accessible_working_directory() {
    let repo = create_real_git_repo_fixture();
    std::fs::write(repo.path().join("tracked.txt"), "after\n").expect("update tracked file");

    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("ses_remote_git".to_string());
    app.session.working_dir = Some(repo.path().display().to_string());
    submit_git_command_and_wait_for_response(&mut app);

    let msg = app.display_messages().last().expect("missing git response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/git"));
    assert!(msg.content.contains("tracked.txt"));
    assert!(
        !msg.content
            .contains("currently only available in a local jcode TUI session")
    );
}

fn submit_git_command_and_wait_for_response(app: &mut App) {
    let expected_session_id = if app.is_remote {
        app.remote_session_id
            .clone()
            .unwrap_or_else(|| app.session.id.clone())
    } else {
        app.session.id.clone()
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut bus_rx = crate::bus::Bus::global().subscribe();
    while bus_rx.try_recv().is_ok() {}

    app.input = "/git".to_string();
    app.submit_input();

    rt.block_on(async {
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), bus_rx.recv())
                .await
                .expect("timed out waiting for git status bus event")
                .expect("bus should stay open");
            let saw_completion_for_app = matches!(
                &event,
                crate::bus::BusEvent::GitStatusCompleted(completed)
                    if completed.session_id == expected_session_id
            );
            super::super::local::handle_bus_event(app, Ok(event));
            if saw_completion_for_app {
                break;
            }
        }
    });
}
