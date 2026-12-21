// Purpose: Connect key and command handlers and stage queued input with its original payload.
// Invariants: Keep image payloads aligned with their markers and preserve command argument order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/accounts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/loop_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/review_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling_runtime_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/core.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// └── crates/jcode-tui/src/tui/app/tests/interleave_images_guard.rs
mod accounts;
mod loop_commands;
#[path = "key_handling/rewind.rs"]
mod rewind;
#[path = "key_handling_runtime_commands.rs"]
mod runtime_commands;
mod update;
use runtime_commands::ssh_runtime_command;

use super::session_persistence::set_remote_improve_mode;
use super::*;
use crate::tui::app as app_mod;
use crate::tui::app::PendingRemoteRewindNotice;
use crate::tui::core;
use rewind::*;

#[cfg(test)]
mod ssh_runtime_routing_tests {
    #[test]
    fn ssh_runtime_aliases_preserve_arguments_and_confirmation() {
        for (input, command, args) in [
            ("/logout openai", "logout", vec!["openai"]),
            (
                "/logout openai confirm",
                "logout",
                vec!["openai", "confirm"],
            ),
            ("/wrapped status", "productivity", vec!["status"]),
            ("/goals", "initiatives", vec![]),
            ("/model-status", "provider_test_coverage", vec![]),
            ("/z", "premium", vec!["normal"]),
            ("/zz", "premium", vec!["toggle-one"]),
            ("/zzz", "premium", vec!["toggle-zero"]),
            ("/zstatus", "premium", vec!["status"]),
        ] {
            let (actual, actual_args) = super::ssh_runtime_command(input).unwrap();
            assert_eq!(actual, command, "{input}");
            assert_eq!(actual_args, args, "{input}");
        }
        for input in [
            "/contextual skill",
            "/home/vm/info",
            "/logout-custom-skill",
            "/improve-custom-skill",
            "/fast-default-custom",
        ] {
            assert!(super::ssh_runtime_command(input).is_none(), "{input}");
        }
    }
}

#[cfg(test)]
pub(in crate::tui::app) use update::reload_stale_remote_server_before_update;
pub(in crate::tui::app) use update::{
    handle_remote_char_input, handle_remote_update_command, send_interleave_now,
};

mod client_commands;
mod model_commands;
mod planning_commands;
mod review_commands;
mod session_commands;
mod workflow_commands;

mod enter;
#[cfg(test)]
pub(in crate::tui::app) use enter::submit_prepared_remote_enter_input;
pub(in crate::tui::app) use enter::{submit_remote_enter_input, submit_remote_slash_input};
mod tiers;
pub(super) use tiers::apply_remote_effort_direction;
use tiers::{apply_remote_speed_direction, request_remote_service_tier};
mod key_events;
pub(in crate::tui::app) use key_events::handle_remote_key;
pub(in crate::tui::app) use key_events::handle_remote_key_event;

fn queue_prepared_remote_input(app: &mut App, prepared: input::PreparedInput) {
    input::stage_queued_input(app, prepared);
}

/// The composer can hot-reload independently of its daemon. Catch a stale
/// connection before dispatching a turn, queueing or steering with a clip.
fn take_remote_draft(app: &mut App, remote: &RemoteConnection) -> Option<input::PreparedInput> {
    if app.intercept_login_or_chat_key() {
        return None;
    }
    input::promote_dropped_images(app);
    if let Some(reason) = remote.video_send_error(&app.pending_images) {
        app.push_display_message(DisplayMessage::error(reason));
        return None;
    }
    // Paths are already promoted; take_prepared_input's second pass is a no-op.
    Some(input::take_prepared_input(app))
}

#[cfg(test)]
mod recovery_queue_guard_tests {
    use super::*;

    #[test]
    fn image_queue_preserves_payload_and_order() {
        let mut app = app_mod::tests::create_test_app();
        app.queued_messages.push("already queued".to_string());
        let images = vec![("image/png".to_string(), "private image payload".to_string())];
        queue_prepared_remote_input(
            &mut app,
            input::PreparedInput {
                image_markers: Default::default(),
                routing_input: None,
                pasted_contents: Vec::new(),
                raw_input: "[pasted text]".to_string(),
                expanded: "expanded private prompt".to_string(),
                images: images.clone(),
            },
        );
        assert!(app.input.is_empty());
        assert_eq!(app.queued_message_images, images);
        assert_eq!(
            app.queued_messages,
            vec!["already queued", "expanded private prompt"]
        );
    }

    #[test]
    fn image_queue_recall_preserves_distinct_markers_and_payloads() {
        let mut app = app_mod::tests::create_test_app();
        for data in ["first", "second"] {
            app.input = "inspect ".into();
            app.cursor_pos = app.input.len();
            super::super::super::input_images::attach_image(
                &mut app,
                "image/png".into(),
                data.into(),
            );
            input::queue_message(&mut app);
        }
        assert!(input::retrieve_pending_message_for_edit(&mut app));
        assert_eq!(app.input, "inspect \n\ninspect [image 1] [image 2]");
        assert_eq!(app.pending_images[0].1, "first");
        assert_eq!(app.pending_images[1].1, "second");
        assert!(app.queued_message_images.is_empty());
    }

    #[test]
    fn text_queue_staging_preserves_submission_order() {
        let mut app = app_mod::tests::create_test_app();
        app.queued_messages.push("first".to_string());
        queue_prepared_remote_input(
            &mut app,
            input::PreparedInput {
                image_markers: Default::default(),
                routing_input: None,
                pasted_contents: Vec::new(),
                raw_input: "second".to_string(),
                expanded: "expanded second".to_string(),
                images: Vec::new(),
            },
        );
        assert_eq!(app.queued_messages, vec!["first", "expanded second"]);
    }
}
