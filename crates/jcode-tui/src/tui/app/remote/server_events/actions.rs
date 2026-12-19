// Purpose: Apply transcript, voice, shell, compaction, split and user interaction events.
// Invariants: Resolve workspace splits before ordinary child launches and preserve the pending prompt for its intended session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/voice_input/preview.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/workspace_client.rs
use super::*;

pub(super) fn handle(app: &mut App, event: ServerEvent) -> bool {
    match event {
        ServerEvent::Transcript { text, mode } => {
            apply_transcript_event(app, text, mode);
            true
        }
        ServerEvent::VoiceActivity { activity } => {
            app.apply_external_voice_activity(activity);
            true
        }
        ServerEvent::InputShellResult { result } => {
            app.push_display_message(DisplayMessage::system(
                crate::message::format_input_shell_result_markdown(&result),
            ));
            app.set_status_notice(crate::message::input_shell_status_notice(&result));
            false
        }
        ServerEvent::Compaction {
            trigger,
            pre_tokens,
            post_tokens,
            tokens_saved,
            duration_ms,
            messages_dropped,
            messages_compacted,
            summary_chars,
            active_messages,
        } => {
            app.handle_compaction_event(crate::compaction::CompactionEvent {
                trigger,
                pre_tokens,
                post_tokens,
                tokens_saved,
                duration_ms,
                messages_dropped,
                messages_compacted,
                summary_chars,
                active_messages,
            });
            false
        }
        ServerEvent::SplitResponse {
            new_session_id,
            new_session_name,
            ..
        } => {
            if app.workspace_client.handle_split_response(&new_session_id) {
                finish_remote_split_launch(app);
                app.pending_split_request = false;
                app.pending_split_startup_message = None;
                app.pending_split_parent_session_id = None;
                app.pending_split_prompt = None;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::system(format!(
                    "Added {} to workspace.",
                    new_session_name,
                )));
                app.set_status_notice(format!("Workspace + {}", new_session_name));
                return false;
            }
            if crate::tui::is_ssh_remote() {
                finish_remote_split_launch(app);
                app.pending_split_request = false;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                // The armed-prompt hotkey forks on the VM. Stage the prompt for
                // a second SSH client, which submits it once attached.
                if let Some(prompt) = app.pending_split_prompt.take() {
                    App::save_startup_submission_for_session(
                        &new_session_id,
                        prompt.content,
                        prompt.images,
                    );
                    let manual = app_mod::ssh_child_manual_command(&new_session_id);
                    match app_mod::spawn_ssh_child_in_new_terminal(&new_session_id) {
                        Ok(true) => {
                            app.push_display_message(DisplayMessage::system(format!(
                                "Prompt launched in {new_session_name} on the remote host (opened in new window)",
                            )));
                            app.set_status_notice(format!("Prompt → {new_session_name}"));
                        }
                        Ok(false) => {
                            app.push_display_message(DisplayMessage::system(format!(
                                "Remote session {new_session_name} created with your prompt staged.\n\nNo terminal found. Open it manually:\n  {manual}",
                            )));
                            app.set_status_notice("Prompt session created");
                        }
                        Err(error) => {
                            app.push_display_message(DisplayMessage::error(format!(
                                "Remote session {new_session_name} was created but failed to open a window: {error}\n\nOpen it manually:\n  {manual}",
                            )));
                            app.set_status_notice("Prompt window failed");
                        }
                    }
                    return true;
                }
                app.set_status_notice(format!(
                    "Remote session created: {new_session_id}. Resume using --ssh and --resume."
                ));
                return false;
            }
            finish_remote_split_launch(app);
            app.pending_split_request = false;
            let startup_message = app.pending_split_startup_message.take();
            let parent_session_id_override = app.pending_split_parent_session_id.take();
            let startup_prompt = app.pending_split_prompt.take();
            let model_override = app.pending_split_model_override.take();
            let provider_key_override = app.pending_split_provider_key_override.take();
            let split_label = app.pending_split_label.take();
            if let Some(startup_message) = startup_message {
                app_mod::commands::prepare_review_spawned_session(
                    &new_session_id,
                    startup_message,
                    model_override,
                    provider_key_override,
                    split_label.clone().map(|label| label.to_ascii_lowercase()),
                    parent_session_id_override,
                );
            } else if let Some(startup_prompt) = startup_prompt {
                App::save_startup_submission_for_session(
                    &new_session_id,
                    startup_prompt.content,
                    startup_prompt.images,
                );
            }
            let exe = app_mod::launch_client_executable();
            let cwd = crate::session::Session::load(&new_session_id)
                .ok()
                .and_then(|session| session.working_dir)
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_dir())
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let socket = jcode_env::var("JCODE_SOCKET").ok();
            match spawn_in_new_terminal(&exe, &new_session_id, &cwd, socket.as_deref()) {
                Ok(true) => {
                    if let Some(label) = split_label.as_deref() {
                        app.push_display_message(DisplayMessage::system(format!(
                            "🔍 {} launched in {}.",
                            label, new_session_name,
                        )));
                        app.set_status_notice(format!("{} launched", label));
                    } else {
                        app.push_display_message(DisplayMessage::system(format!(
                            "✂ Split → {} (opened in new pane/window)",
                            new_session_name,
                        )));
                        app.set_status_notice(format!("Split → {}", new_session_name));
                    }
                }
                Ok(false) => {
                    if let Some(label) = split_label.as_deref() {
                        app.push_display_message(DisplayMessage::system(format!(
                            "🔍 {} session {} created.\n\nNo terminal found. Resume manually:\n  jcode --resume {}",
                            label, new_session_name, new_session_id,
                        )));
                        app.set_status_notice(format!("{} session created", label));
                    } else {
                        app.push_display_message(DisplayMessage::system(format!(
                            "✂ Split → {}\n\nNo terminal found. Resume manually:\n  jcode --resume {}",
                            new_session_name, new_session_id,
                        )));
                    }
                }
                Err(e) => {
                    if let Some(label) = split_label.as_deref() {
                        app.push_display_message(DisplayMessage::error(format!(
                            "{} session {} was created but failed to open a window: {}\n\nResume manually: jcode --resume {}",
                            label, new_session_name, e, new_session_id,
                        )));
                        app.set_status_notice(format!("{} open failed", label));
                    } else {
                        app.push_display_message(DisplayMessage::error(format!(
                            "Split created {} but failed to open window: {}\n\nResume manually: jcode --resume {}",
                            new_session_name, e, new_session_id,
                        )));
                    }
                }
            }
            false
        }
        ServerEvent::CompactResult {
            message, success, ..
        } => crate::tui::app::remote::server_event_handlers::handle_compact_result(
            app, message, success,
        ),
        ServerEvent::ResumeAllResult {
            resumed, message, ..
        } => crate::tui::app::remote::server_event_handlers::handle_resume_all_result(
            app, resumed, message,
        ),
        ServerEvent::AskUser {
            request_id,
            questions,
            ..
        } => {
            app.open_ask_user_dialog(request_id, questions);
            true
        }
        ServerEvent::AskUserClosed { request_id, error } => {
            app.close_ask_user_request(&request_id, error);
            true
        }
        ServerEvent::StdinRequest { .. } => {
            app.set_status_notice("⌨ Interactive terminal detected (command will timeout)");
            false
        }
        ServerEvent::PeerUserMessage {
            content,
            session_id,
            ..
        } => {
            app.handle_peer_user_message(session_id.as_deref(), &content);
            true
        }

        _ => false,
    }
}
