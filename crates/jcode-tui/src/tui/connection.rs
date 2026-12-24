// Purpose: Resolve SSH and serverless labels, working directory, self-development metadata and explicit retries.
// Invariants: Never infer a remote project from the local checkout. Consume each requested SSH retry once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-selfdev-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_overnight.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/tests.rs
// └── crates/jcode-tui/src/tui/ui_header/secondary.rs
use super::*;

/// An SSH-backed socket is not a shared-filesystem local daemon. Keep this
/// distinct from `App::is_remote`, which also describes ordinary local clients.
pub(crate) fn ssh_remote_host() -> Option<String> {
    jcode_env::var("JCODE_SSH_REMOTE")
        .ok()
        .filter(|host| !host.trim().is_empty())
}

/// Label shown in the overscroll status line when this session is backed by
/// a serverless runtime (e.g. `jcode --serverless`, `JCODE_SERVERLESS_RUNTIME`,
/// or a `jcode-runtime-*` socket).
pub(crate) fn serverless_runtime_label() -> Option<String> {
    if let Ok(val) = jcode_env::var("JCODE_SERVERLESS_RUNTIME") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(if trimmed.to_ascii_lowercase().contains("serverless") {
                trimmed.to_string()
            } else {
                format!("serverless · {trimmed}")
            });
        }
    }

    let args: Vec<String> = std::env::args().collect();
    let has_serverless_flag = args.iter().any(|a| a == "--serverless");
    let socket_arg = args
        .iter()
        .position(|a| a == "--socket")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .or_else(|| jcode_env::var("JCODE_SOCKET").ok());

    if let Some(sock) = socket_arg.as_deref() {
        let lower = sock.to_ascii_lowercase();
        if let Some(rest) = lower.split("jcode-runtime-").nth(1) {
            let name = rest.trim_end_matches(".sock").trim();
            if !name.is_empty() {
                return Some(format!("serverless · runtime-{name}"));
            }
            return Some("serverless".to_string());
        }
        if lower.contains("serverless") {
            return Some("serverless".to_string());
        }
    }

    if has_serverless_flag {
        return Some("serverless".to_string());
    }

    None
}

// A submitted prompt is an explicit retry request, not an automatic retry.
// The native SSH adapter consumes this once on the next socket connection.
static USER_REQUESTED_SSH_RECONNECT: AtomicBool = AtomicBool::new(false);

pub(crate) fn request_immediate_ssh_reconnect() {
    USER_REQUESTED_SSH_RECONNECT.store(true, Ordering::Release);
}

#[doc(hidden)]
pub fn take_immediate_ssh_reconnect_request() -> bool {
    USER_REQUESTED_SSH_RECONNECT.swap(false, Ordering::AcqRel)
}

pub(crate) fn is_ssh_remote() -> bool {
    ssh_remote_host().is_some()
}

pub(crate) fn subscribe_metadata(
    remote_working_dir: Option<&str>,
) -> (Option<String>, Option<bool>) {
    if is_ssh_remote() {
        // Never infer a remote project (or self-dev mode) from the laptop cwd.
        return (
            remote_working_dir.map(str::to_string),
            jcode_selfdev_types::client_selfdev_requested().then_some(true),
        );
    }
    let working_dir = std::env::current_dir().map_or_else(
        |error| {
            crate::logging::debug(&format!(
                "Could not read working directory for session subscription: {error}"
            ));
            None
        },
        Some,
    );
    resolve_subscribe_metadata(
        working_dir.as_deref(),
        remote_working_dir,
        jcode_selfdev_types::client_selfdev_requested(),
    )
}

pub(crate) fn resolve_subscribe_metadata(
    client_working_dir: Option<&std::path::Path>,
    remote_working_dir: Option<&str>,
    client_selfdev_requested: bool,
) -> (Option<String>, Option<bool>) {
    let working_dir_str = remote_working_dir
        .map(str::to_string)
        .or_else(|| client_working_dir.map(|p| p.display().to_string()));

    let mut selfdev = client_selfdev_requested;
    if !selfdev && let Some(dir) = client_working_dir {
        let mut current = Some(dir);
        while let Some(path) = current {
            if crate::build::is_jcode_repo(path) {
                selfdev = true;
                break;
            }
            current = path.parent();
        }
    }

    (working_dir_str, if selfdev { Some(true) } else { None })
}
