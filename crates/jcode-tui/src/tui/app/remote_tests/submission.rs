// Purpose: Check pre-history prompts, startup images, skills, paths and hidden continuations.
// Invariants: Keep prompts on the remote path and leave no pending turn for the local loop.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn submit_prepared_remote_input_defers_until_history_loads() {
    // Regression for the intermittent "first prompt vanishes / weird render"
    // bug: when a manual submit lands before the bootstrap History payload is
    // applied, the History handler's `session_changed` branch calls
    // `clear_display_messages()` and wipes the just-echoed user message. The
    // submit path must hold the prompt until history loads instead of echoing
    // and sending it into that race.
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    // History has NOT loaded yet (fresh connect window).
    assert!(!remote.has_loaded_history());

    let prepared = crate::tui::app::input::PreparedInput {
        image_markers: Default::default(),
        routing_input: None,
        pasted_contents: Vec::new(),
        raw_input: "hi".to_string(),
        expanded: "hi".to_string(),
        images: vec![],
    };
    rt.block_on(crate::tui::app::remote::submit_prepared_remote_input(
        &mut app,
        &mut remote,
        prepared,
    ))
    .expect("submit should not error while history is loading");

    // The prompt must be held, not echoed or sent.
    assert!(
        !app.is_processing,
        "submit must not begin a remote send before history loads"
    );
    assert!(
        app.display_messages().iter().all(|m| m.role != "user"),
        "user message must not be echoed before history loads (would be clobbered)"
    );
    let held = app
        .pending_prompt_before_history
        .as_ref()
        .expect("prompt should be held until history loads");
    assert_eq!(held.raw_input, "hi");

    // Once history loads, the post-connect dispatcher fires the held prompt.
    remote.mark_history_loaded();
    rt.block_on(process_remote_followups(&mut app, &mut remote));

    assert!(
        app.pending_prompt_before_history.is_none(),
        "held prompt should be consumed once history is loaded"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "user" && m.content == "hi"),
        "the held prompt should be echoed as a user message after history loads"
    );
    assert!(
        app.is_processing,
        "the held prompt should be sent once history is loaded"
    );
}

#[test]
fn remote_skill_invocation_with_prompt_sends_remote_turn() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    let temp = tempfile::tempdir().expect("create skill dir");
    let skill_dir = temp.path().join(".jcode/skills/remote-skill");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: remote-skill\ndescription: Remote prompt regression skill\n---\nUse it.\n",
    )
    .expect("write skill");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    rt.block_on(crate::tui::app::remote::submit_remote_slash_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: "/remote-skill explain the change".to_string(),
            expanded: "/remote-skill explain the change".to_string(),
            images: vec![],
        },
    ))
    .expect("remote skill prompt should send");

    assert_eq!(app.active_skill.as_deref(), Some("remote-skill"));
    assert!(app.is_processing, "remote skill prompt should start a turn");
    assert!(
        app.display_messages()
            .iter()
            .any(|message| message.role == "user"
                && message.content == "/remote-skill explain the change"),
        "remote skill prompt should be visible as the submitted user turn"
    );
}

#[test]
fn process_remote_followups_auto_submits_staged_startup_prompt() {
    // Regression for issues #267/#268/#76: a headed swarm spawn stages its
    // initial prompt into `app.input` with `submit_input_on_startup = true`
    // (not `queued_messages`). The post-connect dispatcher must still submit it;
    // otherwise the spawned agent shows its prompt but never sends it.
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    app.input = "Classify the issues in /tmp/batch.txt".to_string();
    app.cursor_pos = app.input.len();
    app.submit_input_on_startup = true;

    // The gate predicate is the actual fix site: a staged startup prompt counts
    // as pending work even though no message was queued via `queued_messages`.
    assert!(
        !app.has_queued_followups(),
        "a staged startup prompt is not a queued follow-up"
    );
    assert!(
        app.has_pending_startup_submission(),
        "staged startup prompt should be recognized as pending work so the \
         post-connect dispatcher invokes process_remote_followups"
    );

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    rt.block_on(process_remote_followups(&mut app, &mut remote));

    assert!(
        !app.submit_input_on_startup,
        "startup submission flag should be consumed after dispatch"
    );
    assert!(
        app.input.is_empty(),
        "input should be cleared once the startup prompt is submitted"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|message| message.role == "user"
                && message.content == "Classify the issues in /tmp/batch.txt"),
        "submitting the startup prompt should record it as a user message"
    );
}

#[test]
fn process_remote_followups_waits_for_history_before_sending_startup_image() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    app.input = "Start the fork immediately".to_string();
    let images = vec![("image/png".to_string(), "aW1hZ2U=".to_string())];
    app.pending_images = images.clone();
    app.cursor_pos = app.input.len();
    app.submit_input_on_startup = true;

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    assert!(!remote.has_loaded_history());

    let next_request_id = remote.next_request_id_for_test();
    rt.block_on(process_remote_followups(&mut app, &mut remote));

    assert!(app.submit_input_on_startup);
    assert_eq!(app.input, "Start the fork immediately");
    assert_eq!(app.pending_images, images);
    assert!(!app.is_processing);
    assert!(app.current_message_id.is_none());
    assert!(app.pending_startup_prompt_echo.is_none());
    assert_eq!(remote.next_request_id_for_test(), next_request_id);
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.role == "user")
    );

    handle_server_event(&mut app, startup_history("startup-session"), &mut remote);
    assert!(remote.has_loaded_history());
    assert_eq!(app.remote_session_id.as_deref(), Some("startup-session"));
    assert!(!app.is_processing);
    assert_eq!(remote.next_request_id_for_test(), next_request_id);

    rt.block_on(process_remote_followups(&mut app, &mut remote));
    assert!(!app.submit_input_on_startup);
    assert!(app.input.is_empty());
    assert!(app.pending_images.is_empty());
    assert!(app.is_processing);
    assert!(matches!(app.status, crate::tui::ProcessingStatus::Sending));
    let startup_id = app.current_message_id.expect("startup request was sent");
    assert_eq!(startup_id, next_request_id);
    let sent = app
        .rate_limit_pending_message
        .as_ref()
        .expect("sent payload");
    assert_eq!(sent.content, "Start the fork immediately");
    assert_eq!(sent.images, images);

    let next_request_id = remote.next_request_id_for_test();
    rt.block_on(process_remote_followups(&mut app, &mut remote));
    assert_eq!(remote.next_request_id_for_test(), next_request_id);
    assert_eq!(app.current_message_id, Some(startup_id));
    assert_eq!(
        app.display_messages()
            .iter()
            .filter(|message| {
                message.role == "user" && message.content.starts_with("Start the fork immediately")
            })
            .count(),
        1
    );
    assert!(app.pending_startup_prompt_echo.is_none());
}

#[test]
fn hidden_reload_continuation_stays_busy_after_initial_history() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // The tick path can dispatch a hidden reload reminder before History arrives.
    rt.block_on(crate::tui::app::remote::input_dispatch::begin_remote_send(
        &mut app,
        &mut remote,
        String::new(),
        vec![],
        true,
        Some("Reload complete, continue working".to_string()),
        true,
        0,
    ))
    .expect("hidden continuation sent");
    let request_id = app.current_message_id.expect("hidden continuation sent");
    let started = app.processing_started.expect("processing timer started");
    assert!(app.pending_startup_prompt_echo.is_none());
    assert!(!remote.has_loaded_history());

    handle_server_event(&mut app, startup_history("reload-session"), &mut remote);

    assert!(app.is_processing, "history must not suppress the spinner");
    assert!(matches!(app.status, crate::tui::ProcessingStatus::Sending));
    assert_eq!(app.processing_started, Some(started));
    assert_eq!(app.current_message_id, Some(request_id));
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("retry payload retained");
    assert!(pending.is_system);
    assert_eq!(
        pending.system_reminder.as_deref(),
        Some("Reload complete, continue working")
    );

    handle_server_event(
        &mut app,
        ServerEvent::TextDelta {
            text: "Continuing".to_string(),
        },
        &mut remote,
    );
    assert!(app.is_processing);
    assert!(matches!(
        app.status,
        crate::tui::ProcessingStatus::Streaming
    ));
    // Drain the paced buffer so Done exercises the terminal state immediately.
    let ops = app.stream_buffer.flush();
    app.apply_stream_ops(ops);
    handle_server_event(&mut app, ServerEvent::Done { id: request_id }, &mut remote);
    assert!(!app.is_processing);
    assert!(matches!(app.status, crate::tui::ProcessingStatus::Idle));
    assert!(app.current_message_id.is_none());
}

#[test]
fn remote_dropped_file_path_is_sent_as_a_prompt_not_a_slash_command() {
    // Regression: a terminal file drop like `/tmp/shot.png` starts with `/`, so
    // remote submit routed it to `submit_remote_slash_input`, which fell back to
    // `App::submit_input`. That only sets `pending_turn`, which no remote run
    // loop consumes, so the client hung in "Sending" forever.
    let temp = tempfile::tempdir().expect("create temp dir");
    let file = temp.path().join("shot.png");
    std::fs::write(&file, b"x").expect("write file");
    let dropped = file.to_string_lossy().to_string();

    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    rt.block_on(crate::tui::app::remote::submit_remote_slash_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: dropped.clone(),
            expanded: dropped.clone(),
            images: vec![],
        },
    ))
    .expect("dropped path should send as a normal remote turn");

    assert!(
        app.active_skill.is_none(),
        "a file path must never activate a skill"
    );
    assert!(
        app.is_processing,
        "a dropped path must start a remote turn instead of stranding pending_turn"
    );
    assert!(
        !app.pending_turn,
        "remote submissions must never park on the local-only pending_turn flag"
    );
}

#[test]
fn remote_embedded_known_slash_commands_are_sent_as_prompt_text() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;

    let prompt = "Explain the literal strings \"/help\", `/test`, and /tmp/shot.png.";
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    rt.block_on(crate::tui::app::remote::submit_remote_slash_input(
        &mut app,
        &mut remote,
        crate::tui::app::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: prompt.to_string(),
            expanded: prompt.to_string(),
            images: vec![],
        },
    ))
    .expect("embedded command-looking text should use the remote prompt path");

    assert!(
        app.is_processing,
        "remote prompt should start a remote turn"
    );
    assert!(
        !app.pending_turn,
        "remote prompts must not use local pending_turn"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|message| { message.role == "user" && message.content == prompt })
    );
}

#[test]
fn remote_submit_input_never_strands_a_local_pending_turn() {
    // Safety net: any path that reaches `App::submit_input` while attached to a
    // remote session must queue for the remote tick loop rather than set
    // `pending_turn`, which only the local run loop consumes.
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = crate::tui::app::AppRuntimeMode::RemoteClient;
    app.input = "plain prompt".to_string();
    app.cursor_pos = app.input.len();

    app.submit_input();

    assert!(
        !app.pending_turn,
        "remote submit_input must not set the local-only pending_turn flag"
    );
    assert_eq!(
        app.queued_messages,
        vec!["plain prompt".to_string()],
        "the prompt should be queued for the remote tick loop"
    );
}
