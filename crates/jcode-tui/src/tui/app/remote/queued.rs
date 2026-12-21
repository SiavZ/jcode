// Purpose: Explain startup deferrals, bound automatic reload attempts and drain queued commands.
// Invariants: Run one queued command through normal Enter handling and restore the original composer on error.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// └── crates/jcode-tui/src/tui/app/remote_followups.rs
use super::*;

/// Record (once per distinct reason) why the restored startup auto-submit is
/// being deferred. This makes "headed-spawn prompt seen but never sent" cases
/// debuggable without spamming a log line on every event-loop tick.
pub(super) fn note_startup_submit_deferred(app: &mut App, reason: &'static str) {
    if !app.submit_input_on_startup {
        // Nothing pending; clear any stale reason so the next deferral logs.
        app.startup_submit_deferred_reason = None;
        return;
    }
    if app.startup_submit_deferred_reason == Some(reason) {
        return;
    }
    app.startup_submit_deferred_reason = Some(reason);
    crate::logging::info(&format!(
        "Startup auto-submit deferred: {reason} (input_chars={}, pending_images={})",
        app.input.chars().count(),
        app.pending_images.len(),
    ));
}

/// Older hosted daemons publish `Starting` before waiting for background
/// jobs. They still serve History, but reject messages with `Reloading` and
/// never disconnect while a job is active. Match their admission check, not
/// `recent_reload_state`, which can delete another daemon's stale marker.
pub(super) fn hosted_reload_delay(app: &App, remote: &RemoteConnection) -> Option<Duration> {
    if app.remote_provider_name.as_deref() != Some("serverless") || crate::tui::is_ssh_remote() {
        return None;
    }
    let marker = crate::server::ReloadState::load()?;
    if marker.phase != crate::server::ReloadPhase::Starting
        || marker.pid != remote.local_peer_pid()?
    {
        return None;
    }
    let modified = match std::fs::metadata(crate::server::reload_marker_path())
        .and_then(|metadata| metadata.modified())
    {
        Ok(modified) => modified,
        // The daemon can finish reloading between loading and checking the marker.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            crate::logging::warn(&format!("Cannot check hosted reload marker age: {err}"));
            return None;
        }
    };
    let age = modified.elapsed().unwrap_or_else(|err| {
        crate::logging::debug(&format!("Hosted reload marker is in the future: {err}"));
        Duration::ZERO
    });
    // The daemon rejects up to and including the age limit.
    Some(RELOAD_MARKER_MAX_AGE.checked_sub(age)? + Duration::from_millis(100))
}

/// Fire a pending server reload (newer binary on disk, or a server/client
/// runtime-identity mismatch that the History handler intentionally deferred).
///
/// Extracted so it can run BEFORE the `has_loaded_history` gate in
/// `process_remote_followups`: the runtime-identity defer path never marks
/// history as loaded, so the reload must be allowed to fire while history is
/// still pending, otherwise the connection stalls indefinitely on
/// "Loading session...".
/// Returns true only when follow-ups must wait for a reload or admission.
pub(super) async fn dispatch_pending_server_reload(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    app.pending_server_reload = false;
    let mut requested = false;
    if app.auto_server_reload {
        // Defense-in-depth for issue #277: a correct reload only needs to
        // happen once. If we keep being told a newer binary is available
        // after several auto-reloads, treat it as a false-positive loop and
        // stop hammering the server (which would otherwise flicker the UI).
        if app.server_auto_reload_attempts >= MAX_AUTO_SERVER_RELOADS {
            crate::logging::warn(&format!(
                "Suppressing server auto-reload after {} attempts; server keeps reporting an update (possible reload loop, issue #277)",
                app.server_auto_reload_attempts
            ));
            app.push_display_message(DisplayMessage::system(
                "ℹ Server keeps reporting a newer binary after repeated reloads; auto-reload paused to avoid a loop. Use `/reload` manually if needed.".to_string(),
            ));
            app.set_status_notice("Server auto-reload paused (possible loop)");
        } else {
            app.server_auto_reload_attempts += 1;
            requested = true;
            app.append_reload_message("Reloading server with newer binary...");
            if let Err(err) = remote.reload().await {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to auto-reload server: {}. Use `/reload` to retry.",
                    err
                )));
                app.set_status_notice("Server update available - auto reload failed");
            }
        }
    } else {
        app.push_display_message(DisplayMessage::system(
            "ℹ Newer server binary detected. Auto-reload is disabled by `display.auto_server_reload = false`. Use `/reload` manually when you're ready.".to_string(),
        ));
        app.set_status_notice("Server update available - manual /reload recommended");
    }
    if remote.has_loaded_history()
        && let Some(delay) = hosted_reload_delay(app, remote)
    {
        app.remote_queue_retry_not_before = Some(Instant::now() + delay);
        app.set_status_notice("Waiting for server reload before sending");
        return true;
    }
    requested
}

/// Run the oldest command queued with Ctrl+Enter through the same path as a
/// plain Enter, so it behaves exactly as if the user typed it now. One per
/// call: if it starts a turn, the rest wait for that turn to end.
pub(super) async fn run_next_queued_remote_command(app: &mut App, remote: &mut RemoteConnection) {
    if app.queued_commands.is_empty() {
        return;
    }
    let command = app.queued_commands.remove(0);
    crate::logging::info(&format!("Running queued command: {}", command));
    let draft = input::swap_in_queued_command(app, command.clone());
    let result = key_handling::submit_remote_enter_input(app, remote).await;
    input::restore_composer_draft(app, draft);
    if let Err(error) = result {
        app.push_display_message(DisplayMessage::error(format!(
            "Queued command {} failed: {}",
            command, error
        )));
    }
}
