// Purpose: Apply local login, catalog, task, shell and tool results to the active client.
// Invariants: Respect session ownership and keep status-only activity out of the transcript.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/productivity.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/app/voice_input.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/background_delivery_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/execute.rs
use super::*;

use super::background::{
    handle_background_task_completed, handle_background_task_progress,
    handle_background_task_stalled,
};
pub(in crate::tui::app) fn handle_bus_event(
    app: &mut App,
    bus_event: std::result::Result<BusEvent, RecvError>,
) -> bool {
    match bus_event {
        Ok(BusEvent::BackgroundTaskCompleted(task)) => {
            handle_background_task_completed(app, task);
            true
        }
        Ok(BusEvent::BackgroundTaskProgress(progress)) => {
            handle_background_task_progress(app, progress);
            true
        }
        Ok(BusEvent::BackgroundTaskStalled(task)) => {
            handle_background_task_stalled(app, task);
            true
        }
        Ok(BusEvent::InputShellCompleted(shell)) => {
            handle_input_shell_completed(app, shell);
            true
        }
        Ok(BusEvent::ClipboardPasteCompleted(result)) => {
            app.handle_clipboard_paste_completed(result)
        }
        Ok(BusEvent::ModelRefreshCompleted(result)) => {
            app.handle_model_refresh_completed(result);
            true
        }
        Ok(BusEvent::UiActivity(activity)) => handle_ui_activity(app, activity),
        Ok(BusEvent::GitStatusCompleted(result)) => {
            crate::tui::app::commands::handle_git_status_completed(app, result);
            true
        }
        Ok(BusEvent::ProductivityReportReady(event)) => {
            app.handle_productivity_report_ready(event);
            true
        }
        Ok(BusEvent::MermaidRenderCompleted) => true,
        Ok(BusEvent::GitInfoRefreshed) => true,
        Ok(BusEvent::ClientBinaryChanged) => app.maybe_hot_reload_onto_new_binary(),
        Ok(BusEvent::UsageReport(results)) => {
            app.handle_usage_report(results);
            true
        }
        Ok(BusEvent::UsageReportProgress(progress)) => {
            app.handle_usage_report_progress(progress);
            true
        }
        Ok(BusEvent::SavedAccountLoginCompleted(completion)) => {
            let success = completion.login.success;
            let provider = completion.login.provider.clone();
            let handled = app.handle_saved_account_login_completed(completion);
            if handled && success {
                app.release_rate_limit_hold_after_credentials_changed(Some(&provider));
            }
            handled
        }
        Ok(BusEvent::LoginCompleted(login)) => {
            let success = login.success;
            let provider = login.provider.clone();
            app.handle_login_completed(login);
            if success {
                app.release_rate_limit_hold_after_credentials_changed(Some(&provider));
            }
            true
        }
        Ok(BusEvent::OnboardingModelValidated(result)) => {
            app.handle_onboarding_model_validated(result)
        }
        Ok(BusEvent::ModelsUpdated) => {
            app.invalidate_model_picker_cache();
            app.maybe_apply_event_driven_onboarding_model();
            true
        }
        Ok(BusEvent::ModelUsageUpdated(_)) => {
            app.invalidate_model_picker_cache();
            true
        }
        Ok(BusEvent::AuthCatalogRefreshReady) => {
            app.finish_auth_catalog_refresh();
            true
        }
        Ok(BusEvent::ProviderModelActivated {
            session_id,
            model,
            provider_key,
            message,
            open_picker,
        }) => {
            if session_id != app.session.id {
                return false;
            }
            app.provider_session_id = None;
            app.session.provider_session_id = None;
            app.upstream_provider = None;
            app.invalidate_model_picker_cache();
            app.update_context_limit_for_model(&model, None);
            app.session.provider_key = provider_key.or_else(|| {
                crate::provider::MultiProvider::session_provider_key_after_model_switch(
                    &model,
                    app.provider.name(),
                    app.session.provider_key.as_deref(),
                )
            });
            app.session.model = Some(model.clone());
            let _ = app.session.save();
            if !app.auth_catalog_refresh_pending {
                app.push_display_message(crate::tui::DisplayMessage::system(message));
            }
            app.set_status_notice(format!("Model → {}", model));
            if open_picker {
                app.open_model_picker();
            }
            true
        }
        Ok(BusEvent::UpdateStatus(status)) => {
            app.handle_update_status(status);
            true
        }
        Ok(BusEvent::SessionUpdateStatus(status)) => {
            app.handle_session_update_status(status);
            true
        }
        Ok(BusEvent::DictationCompleted {
            dictation_id,
            session_id,
            text,
            mode,
        }) => {
            if !app.owns_dictation_event(&dictation_id, session_id.as_deref()) {
                return false;
            }
            app.handle_local_dictation_completed(text, mode);
            true
        }
        Ok(BusEvent::DictationFailed {
            dictation_id,
            session_id,
            message,
        }) => {
            if !app.owns_dictation_event(&dictation_id, session_id.as_deref()) {
                return false;
            }
            app.handle_dictation_failure(message);
            true
        }
        Ok(BusEvent::VoiceInputWake) => app.handle_voice_input_wake_local(),
        Ok(BusEvent::CompactionFinished) => app.poll_compaction_completion(),
        Ok(BusEvent::SidePanelUpdated(update)) => {
            if update.session_id == app.session.id {
                app.set_side_panel_snapshot(update.snapshot);
                true
            } else {
                false
            }
        }
        Ok(BusEvent::TodoUpdated(event)) => {
            if event.session_id == app.session.id {
                app.update_terminal_title();
                app.refresh_todos_view_now()
            } else {
                false
            }
        }
        Ok(BusEvent::ManualToolCompleted(result)) => {
            handle_manual_tool_completed(app, result);
            true
        }
        _ => false,
    }
}

pub(in crate::tui::app) fn handle_ui_activity(app: &mut App, activity: UiActivity) -> bool {
    let Some(session_id) = app.active_client_session_id() else {
        return false;
    };
    if !activity.is_visible_to_session(session_id) {
        return false;
    }

    match activity.kind {
        UiActivityKind::Background => {
            if !app.upsert_running_background_task_started(&activity.message) {
                app.push_display_message(DisplayMessage::background_task(activity.message.clone()))
            }
        }
        UiActivityKind::Auth | UiActivityKind::Catalog => {
            if activity.message.trim().is_empty() {
                // Status-only lifecycle updates should not leave blank transcript
                // entries.
            } else if activity.kind == UiActivityKind::Catalog
                && crate::message::parse_background_task_progress_notification_markdown(
                    &activity.message,
                )
                .is_some()
            {
                app.upsert_running_background_task_progress(&activity.message);
            } else {
                app.push_display_message(DisplayMessage::system(activity.message.clone()))
            }
        }
    }
    if let Some(status_notice) = activity.status_notice {
        app.set_status_notice(status_notice);
    }
    true
}

fn handle_manual_tool_completed(app: &mut App, result: ManualToolCompleted) {
    if result.session_id != app.session.id {
        return;
    }

    let display_output = if result.is_error
        && !result.output.starts_with("Error:")
        && !result.output.starts_with("error:")
        && !result.output.starts_with("Failed:")
    {
        format!("Error: {}", result.output)
    } else {
        result.output.clone()
    };
    let _ = app.replace_latest_tool_display_message(
        result.tool_call.id.as_str(),
        result.title.clone(),
        display_output,
    );

    app.add_provider_message(Message::tool_result_with_duration(
        &result.tool_call.id,
        &result.output,
        result.is_error,
        Some(result.duration_ms),
    ));
    app.session.add_message_with_duration(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: result.tool_call.id.clone(),
            content: result.output.clone(),
            is_error: if result.is_error { Some(true) } else { None },
        }],
        Some(result.duration_ms),
    );
    let _ = app.session.save();

    if result.tool_call.name == "subagent" {
        app.subagent_status = None;
        app.set_status_notice(if result.is_error {
            "Subagent failed"
        } else {
            "Subagent completed"
        });
    }
}

fn handle_input_shell_completed(app: &mut App, shell: InputShellCompleted) {
    if shell.session_id != app.session.id {
        return;
    }

    app.push_display_message(DisplayMessage::system(
        crate::message::format_input_shell_result_markdown(&shell.result),
    ));
    app.set_status_notice(crate::message::input_shell_status_notice(&shell.result));
}
