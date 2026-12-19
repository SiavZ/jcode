// Purpose: Verify /skills listing and dialog, remote /mcp dialog round trips and slash skill invocation with prompts, images, unknown and endorsed skills.
// Invariants: An unknown or uninstalled skill sends nothing to the model, and project skills added on disk are visible without a restart.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/skill/endorsed.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn skills_command_lists_loaded_and_endorsed_skills() {
    let mut app = create_test_app();

    assert!(super::super::state_ui::handle_info_command(
        &mut app,
        "/skills list"
    ));
    let content = app.display_messages().last().unwrap().content.clone();

    assert!(content.contains("Loaded skills"), "{content}");
    assert!(
        content.contains("Endorsed skills (recommended by jcode)"),
        "{content}"
    );
    // Every endorsed skill should appear with an install status marker.
    for endorsed in crate::skill::endorsed_skills() {
        assert!(
            content.contains(&format!("/{}", endorsed.name)),
            "expected endorsed skill /{} in:\n{content}",
            endorsed.name
        );
    }
    assert!(
        content.contains("[installed]") || content.contains("[not installed]"),
        "{content}"
    );
    // NVIDIA CUDA-X skills are grouped under their own category with install hints.
    assert!(content.contains("NVIDIA CUDA-X"), "{content}");
    assert!(
        content.contains("/cuopt-numerical-optimization-api-python"),
        "{content}"
    );
    assert!(
        content.contains("install: npx skills add nvidia/skills"),
        "{content}"
    );
    assert!(
        content.contains("https://github.com/NVIDIA/skills"),
        "{content}"
    );
    assert_eq!(
        app.display_messages().last().unwrap().title.as_deref(),
        Some("Skills")
    );
}

#[test]
fn skills_command_marks_active_skill_in_remote_mode() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_skills = vec!["optimization".to_string(), "firefox-browser".to_string()];
    app.active_skill = Some("optimization".to_string());

    assert!(super::super::state_ui::handle_info_command(
        &mut app,
        "/skills list"
    ));
    let content = app.display_messages().last().unwrap().content.clone();

    assert!(content.contains("- /optimization (active)"), "{content}");
    assert!(content.contains("- /firefox-browser\n"), "{content}");
    // Endorsed list should mark remote-installed skills as installed.
    assert!(
        content.contains("/firefox-browser [installed]"),
        "{content}"
    );
}

#[test]
fn skills_command_opens_dialog_with_project_skill() {
    let mut app = create_test_app();
    let temp = tempfile::tempdir().expect("tempdir");
    let skill_dir = temp
        .path()
        .join(".jcode")
        .join("skills")
        .join("dialog-skill");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: dialog-skill\ndescription: Shown in the dialog\n---\nBody\n",
    )
    .expect("write SKILL.md");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());

    assert!(super::super::state_ui::handle_info_command(
        &mut app, "/skills"
    ));
    let dialog = app.dialog.as_ref().expect("skills dialog opens");
    assert!(!dialog.is_mcp());
    let row = dialog
        .item_summaries()
        .into_iter()
        .find(|row| row.starts_with("dialog-skill"))
        .expect("project skill listed");
    assert!(row.contains("project"), "{row}");

    // Esc saves nothing and, like Claude Code, says so.
    let messages = app.display_messages().len();
    app.handle_dialog_key_offline(KeyCode::Esc, KeyModifiers::empty());
    assert!(app.dialog.is_none());
    assert_eq!(app.display_messages().len(), messages + 1);
    assert_eq!(
        app.display_messages().last().map(|m| m.content.as_str()),
        Some("No changes")
    );
}

#[test]
fn remote_mcp_command_opens_dialog_and_applies_daemon_reply() {
    use crate::protocol::ServerEvent;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.is_remote = true;
    app.input = "/mcp".to_string();
    app.cursor_pos = app.input.len();

    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("remote /mcp should succeed");
    assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.is_mcp()));
    let id = app.mcp_request_id.expect("mcp runtime command sent");

    app.handle_server_event(
        ServerEvent::RuntimeCommandResult {
            id,
            command: "mcp".into(),
            data: serde_json::json!({"servers": [{"name": "github", "status": "connected",
                "enabled": true, "transport": "stdio", "target": "gh-mcp",
                "source": "~/.jcode/mcp.json", "tools": []}]}),
            message: String::new(),
        },
        &mut remote,
    );
    assert_eq!(app.mcp_request_id, None);
    let rows = app.dialog.as_ref().unwrap().item_summaries();
    // Claude Code's facts for a connected server with no tools.
    assert_eq!(rows, ["github · no tools · connected"]);

    // Enter opens the server; Reconnect sends `mcp reconnect github`.
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(
        app.dialog.as_ref().unwrap().item_summaries(),
        ["Reconnect", "Disable"]
    );
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();
    let id = app.mcp_request_id.expect("reconnect sent");
    app.handle_server_event(
        ServerEvent::RuntimeCommandResult {
            id,
            command: "mcp".into(),
            data: serde_json::json!({"servers": []}),
            message: "Reconnected to github.".into(),
        },
        &mut remote,
    );
    // Like Claude Code, a reconnect closes the dialog and reports in the transcript.
    assert!(app.dialog.is_none());
    assert_eq!(
        app.display_messages().last().unwrap().content,
        "Reconnected to github."
    );
}

/// Regression for issue #431 (and #457): skills added on disk after startup
/// must show up in `/skills` and the skills snapshot without a session
/// restart. With the session-scoped project overlay, project-local skills are
/// visible immediately, without even running `/skills` first.
#[test]
fn skills_command_refreshes_registry_from_disk_before_listing() {
    let mut app = create_test_app();

    // Point the session at a fresh project dir and add a project-local skill
    // after the app (and its skill snapshot) was created.
    let temp = tempfile::tempdir().expect("tempdir");
    let skill_dir = temp.path().join(".jcode").join("skills").join("late-skill");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: late-skill\ndescription: Added after startup\n---\n# Late skill\n",
    )
    .expect("write SKILL.md");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());

    // Project-local skills are a session overlay composed at read time, so
    // the new skill is available immediately (issue #457).
    assert!(
        app.current_skills_snapshot().get("late-skill").is_some(),
        "project-local skill must be visible immediately without reload"
    );

    assert!(super::super::state_ui::handle_info_command(
        &mut app,
        "/skills list"
    ));
    let content = app.display_messages().last().unwrap().content.clone();

    assert!(
        content.contains("- /late-skill"),
        "expected late-added skill in /skills output:\n{content}"
    );
    assert!(
        app.current_skills_snapshot().get("late-skill").is_some(),
        "registry snapshot must be synced so /late-skill invocations resolve"
    );
}

#[test]
fn skill_invocation_with_prompt_activates_and_submits_in_one_turn() {
    let mut app = create_test_app();
    let temp = tempfile::tempdir().expect("tempdir");
    let skill_dir = temp.path().join(".jcode/skills/prompt-skill");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: prompt-skill\ndescription: Prompt regression skill\n---\nUse it.\n",
    )
    .expect("write skill");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
    app.input = "/prompt-skill \"then type prompt here and all that\"".to_string();
    app.cursor_pos = app.input.len();

    app.submit_input();

    assert_eq!(app.active_skill.as_deref(), Some("prompt-skill"));
    assert!(app.is_processing, "the trailing prompt should start a turn");
    let submitted = app
        .session
        .messages
        .last()
        .expect("submitted session message");
    assert!(matches!(
        submitted.content.as_slice(),
        [ContentBlock::Text { text, .. }] if text == "then type prompt here and all that"
    ));
}

#[test]
fn skill_invocation_with_prompt_attaches_pending_image_to_user_message() {
    let mut app = create_test_app();
    let temp = tempfile::tempdir().expect("tempdir");
    let skill_dir = temp.path().join(".jcode/skills/image-skill");
    std::fs::create_dir_all(&skill_dir).expect("create skill dir");
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: image-skill\ndescription: Image attachment regression skill\n---\nUse it.\n",
    )
    .expect("write skill");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
    app.pending_images = vec![("image/png".to_string(), "ZmFrZSBwbmcgYnl0ZXM=".to_string())];
    app.input = "/image-skill describe this screenshot".to_string();
    app.cursor_pos = app.input.len();

    app.submit_input();

    assert_eq!(app.active_skill.as_deref(), Some("image-skill"));
    assert!(app.is_processing, "the trailing prompt should start a turn");
    assert!(
        app.pending_images.is_empty(),
        "pending images must be consumed by the submitted turn"
    );
    let submitted = app
        .session
        .messages
        .last()
        .expect("submitted session message");
    assert_eq!(submitted.role, Role::User);
    assert!(matches!(
        submitted.content.as_slice(),
        [
            ContentBlock::Image { media_type, data },
            ContentBlock::Text { text, .. },
        ] if media_type == "image/png"
            && data == "ZmFrZSBwbmcgYnl0ZXM="
            && text == "describe this screenshot"
    ));
}

#[test]
fn unknown_skill_invocation_surfaces_error_and_sends_nothing() {
    let mut app = create_test_app();
    let temp = tempfile::tempdir().expect("tempdir");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
    app.input = "/definitely-not-a-real-skill".to_string();
    app.cursor_pos = app.input.len();
    let session_messages_before = app.session.messages.len();

    app.submit_input();

    assert!(!app.is_processing, "unknown skill must not start a turn");
    assert_eq!(
        app.session.messages.len(),
        session_messages_before,
        "no message should be sent to the model"
    );
    assert!(app.active_skill.is_none());
    let last = app.display_messages().last().expect("error message");
    assert_eq!(last.role, "error");
    assert_eq!(last.content, "Unknown skill: /definitely-not-a-real-skill");
}

#[test]
fn endorsed_but_not_installed_skill_invocation_surfaces_install_hint() {
    let mut app = create_test_app();
    // Empty working dir so no endorsed skill is actually installed there.
    let temp = tempfile::tempdir().expect("tempdir");
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());

    let endorsed = crate::skill::endorsed_skills()
        .iter()
        .find(|endorsed| {
            endorsed.install.is_some() && app.current_skills_snapshot().get(endorsed.name).is_none()
        })
        .expect("an endorsed skill with an install hint that is not installed");

    app.input = format!("/{}", endorsed.name);
    app.cursor_pos = app.input.len();
    let session_messages_before = app.session.messages.len();

    app.submit_input();

    assert!(!app.is_processing, "missing skill must not start a turn");
    assert_eq!(
        app.session.messages.len(),
        session_messages_before,
        "no message should be sent to the model"
    );
    assert!(app.active_skill.is_none());
    let last = app.display_messages().last().expect("error message");
    assert_eq!(last.role, "error");
    assert!(
        last.content.contains(&format!(
            "Skill /{} is endorsed but not installed",
            endorsed.name
        )),
        "{}",
        last.content
    );
    assert!(
        last.content
            .contains(&format!("`{}`", endorsed.install.unwrap())),
        "install hint missing from: {}",
        last.content
    );
    assert!(
        !last.content.contains("Unknown skill"),
        "endorsed skill must not be reported as a typo: {}",
        last.content
    );
}
