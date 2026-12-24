// Purpose: Run the TUI client and open sessions in new terminal windows.
// Invariants: The terminal is restored before a requested exec runs.
// Outbound module/file tree:
// src/cli/tui_launch.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-app-core/src/startup_profile.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/herdr.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_move.rs
// ├── src/cli/companion_autostart.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/selfdev.rs
// ├── src/cli/ssh.rs
// ├── src/cli/terminal.rs
// ├── src/cli/tui_launch/cloud_resume.rs
// ├── src/cli/tui_launch/plain_client.rs
// ├── src/cli/tui_launch/replay_command.rs
// ├── src/cli/tui_launch/session_picker.rs
// └── src/cli/tui_launch/tests.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use anyhow::Result;

use crate::{id, logging, server, setup_hints, startup_profile, tui};

use super::hot_exec::{execute_requested_action, has_requested_action};

use super::terminal::{
    init_tui_runtime, print_session_resume_hint, set_current_session, spawn_session_signal_watchers,
};

pub(crate) use crate::session_launch::resumed_window_title;

mod cloud_resume;
mod plain_client;
mod replay_command;
mod session_picker;

pub use plain_client::run_client;
pub use replay_command::run_replay_command;
pub use session_picker::list_sessions;

#[derive(Default)]
pub struct TuiLaunchOptions {
    pub resume_session: Option<String>,
    /// Model switch requested via `--model-from-session`.
    pub startup_model: Option<String>,
    pub local_resume_from: Option<u32>,
    pub startup_hints: Option<setup_hints::StartupHints>,
    pub server_spawning: bool,
    pub fresh_spawn: bool,
    pub remote_working_dir: Option<String>,
    pub agent_profile_name: Option<String>,
    pub onboarding_sim: bool,
    pub update_sim: bool,
    pub initial_model_spec: Option<String>,
}

pub async fn run_tui_client(options: TuiLaunchOptions) -> Result<()> {
    let TuiLaunchOptions {
        resume_session,
        startup_model,
        local_resume_from,
        startup_hints,
        server_spawning,
        fresh_spawn,
        remote_working_dir,
        agent_profile_name,
        onboarding_sim,
        update_sim,
        initial_model_spec,
    } = options;
    startup_profile::mark("tui_client_enter");
    if agent_profile_name.is_some() && resume_session.is_some() {
        anyhow::bail!("--agent cannot be used when resuming or attaching to a session");
    }
    let (terminal, tui_runtime) = init_tui_runtime()?;
    startup_profile::mark("tui_terminal_init");
    startup_profile::mark("mermaid_picker");
    startup_profile::mark("config_load");
    startup_profile::mark("keyboard_enhancement");
    startup_profile::mark("terminal_modes");

    if let Some(ref session_id) = resume_session {
        set_current_session(session_id);
    }
    let native_ssh = jcode_env::var_os("JCODE_SSH_REMOTE").is_some();
    if !native_ssh {
        spawn_session_signal_watchers();
    }
    super::companion_autostart::spawn_if_needed(native_ssh);

    if native_ssh {
        let host = jcode_env::var("JCODE_SSH_REMOTE").unwrap_or_default();
        let label = resume_session.as_deref().unwrap_or("new session");
        crate::process_title::set_client_remote_display_title(
            &host,
            label,
            super::selfdev::client_selfdev_requested(),
        );
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::SetTitle(format!("jcode SSH {host} {label}"))
        );
    } else if let Some(ref session_id) = resume_session {
        let session_name = id::extract_session_name(session_id)
            .map(|s| s.to_string())
            .unwrap_or_else(|| session_id.clone());
        let is_selfdev = super::selfdev::client_selfdev_requested();
        if let Some(server_info) =
            crate::registry::find_server_by_socket_sync(&server::socket_path())
        {
            crate::process_title::set_client_remote_display_title(
                &server_info.name,
                &session_name,
                is_selfdev,
            );
        } else {
            crate::process_title::set_client_display_title(&session_name, is_selfdev);
        }
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::SetTitle(resumed_window_title(session_id))
        );
    } else {
        crate::process_title::set_client_generic_title(super::selfdev::client_selfdev_requested());
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::SetTitle("jcode"));
    }
    startup_profile::mark("terminal_title");

    let mut app = if let (Some(owner), Some(id)) = (local_resume_from, &resume_session) {
        tui::App::new_for_local_resume(id.clone(), owner)
    } else {
        tui::App::new_for_remote_with_options(resume_session.clone(), fresh_spawn)
    };
    if let Some(model_spec) = initial_model_spec {
        app.set_initial_model_spec(model_spec);
    }
    if should_show_server_spawning(server_spawning).await {
        app.set_server_spawning();
    }
    if let Some(spec) = startup_model {
        app.set_startup_model_switch(spec);
    }
    if onboarding_sim {
        app.start_onboarding_simulator_on_launch();
    }
    if update_sim {
        app.start_update_simulator_on_launch();
    }
    startup_profile::mark("app_new_for_remote");
    if resume_session.is_none()
        && let Some(hints) = startup_hints
    {
        apply_startup_hints(&mut app, hints);
    }

    if let Some(name) = agent_profile_name.as_deref() {
        app.set_pending_startup_notice(
            "Session instruction profile",
            format!("Requested agent profile: {name}. Markdown profiles support optional YAML frontmatter. Once the server accepts this profile, its Markdown instructions take effect. Model, tools and permissions remain unchanged."),
        );
    }

    startup_profile::mark("pre_run_remote");
    startup_profile::report_to_log();

    let result = app
        .run_remote(terminal, remote_working_dir, agent_profile_name)
        .await;

    // On the error path, `?` returns here while `tui_runtime` is still alive, so
    // its `Drop` guarantees the terminal is restored (issue #214). On the happy
    // path we hand the run result to the guard so it can skip the restore when
    // we are about to exec a follow-up process.
    let run_result = result?;

    if native_ssh {
        // No local exec/reload may escape the SSH lifetime guard or inherit
        // remote session IDs as if they referred to laptop session files.
        tui_runtime.finish(true);
        if let Some(handoff) = run_result.cloud_handoff.clone() {
            // `/local` from a cloud attach: the SSH guard in `ssh.rs` must
            // close before we exec, so hand the target back to it.
            super::cloud_move::stash_handoff(handoff);
            return Ok(());
        }
        if let Some(session_id) = run_result.reload_session.as_deref() {
            // The owning SSH guard closes its transport before the re-exec.
            // Never hand a remote ID to hot_reload, which resumes locally.
            super::ssh::stash_client_reload(session_id.to_string());
            return Ok(());
        }
        if has_requested_action(&run_result) {
            anyhow::bail!(
                "local reload/update actions are unavailable during SSH attach; reconnect after updating explicitly"
            );
        }
        if run_result.exit_code.is_some_and(|code| code != 0) {
            anyhow::bail!(
                "SSH client exited with code {}",
                run_result.exit_code.unwrap()
            );
        }
        if let Some(ref session_id) = run_result.session_id {
            print_session_resume_hint(session_id);
        }
        crate::tui::herdr::release();
        return Ok(());
    }

    // A cloud handoff execs a fresh client that does not adopt the inherited
    // terminal (no JCODE_RESUMING) and prints SSH progress first. Restore fully
    // so it starts on a clean screen instead of drawing over the stale frame.
    tui_runtime.finish_for_run_result(&run_result, false);

    if let Some(code) = run_result.exit_code {
        std::process::exit(code);
    }

    if let Some(handoff) = run_result.cloud_handoff.clone() {
        return super::cloud_move::exec_handoff(handoff);
    }

    execute_requested_action(&run_result)?;

    if !has_requested_action(&run_result)
        && let Some(ref session_id) = run_result.session_id
    {
        print_session_resume_hint(session_id);
    }
    if !has_requested_action(&run_result) {
        // The user quit (reload/update exec back into jcode in this pane and
        // keep reporting, so they must not release it).
        crate::tui::herdr::release();
    }

    Ok(())
}

async fn should_show_server_spawning(server_spawning: bool) -> bool {
    if !server_spawning {
        return false;
    }

    let socket_path = server::socket_path();
    if server::has_live_listener(&socket_path).await {
        logging::info(&format!(
            "Skipping stale startup phase: server already listening at {}",
            socket_path.display()
        ));
        return false;
    }

    true
}

fn apply_startup_hints(app: &mut tui::App, hints: setup_hints::StartupHints) {
    if let Some(status_notice) = hints.status_notice {
        app.set_status_notice(status_notice);
    }
    if let Some((title, message)) = hints.display_message {
        // Stash the card so it survives the remote History bootstrap, which
        // clears the transcript for a brand-new session and would otherwise make
        // the hint flash for a moment and then disappear on the idle screen.
        app.set_pending_startup_notice(title, message);
    }
    if let Some(message) = hints.auto_send_message {
        app.queue_startup_message(message);
    }
}

// Session-launching helpers live in the core `session_launch` module so that
// lower layers (server, restart_snapshot, tool) can relaunch sessions without
// depending on `cli`. Re-exported here for the CLI's own callers.
pub use crate::session_launch::{
    spawn_resume_in_new_terminal, spawn_resume_in_new_terminal_with_provider,
    spawn_selfdev_in_new_terminal, spawn_selfdev_in_new_terminal_with_provider,
};

#[cfg(test)]
mod tests;
