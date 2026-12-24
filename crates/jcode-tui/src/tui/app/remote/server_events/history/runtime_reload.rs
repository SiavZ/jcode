// Purpose: Reload a stale or mismatched server before its History is applied.
// Invariants: Remember the session id before History is deferred. The loop guard stops repeated reloads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/history/runtime_reload.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_identity.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/mod.rs
use super::*;

/// Returns true once a server reload is staged, so History must wait for it.
pub(super) fn defer_history(
    app: &mut App,
    session_id: &str,
    server_name: &Option<String>,
    server_icon: &Option<String>,
    server_version: &Option<String>,
    server_has_update: Option<bool>,
) -> bool {
    // Do not defer authoritative history behind a reload this client
    // cannot perform automatically, including hot-exec resume handoffs.
    // An owned daemon may wait for background work before it can
    // upgrade. Once dispatch will only show a notice, accept History
    // so a prompt held during attach can actually be sent.
    // The F2 daemon was just started from this exact executable.
    // Reloading mid-handoff would lose the one-shot continuation.
    if !app.awaiting_local_history()
        && app.auto_server_reload
        && app.server_auto_reload_attempts < MAX_AUTO_SERVER_RELOADS
        && !crate::tui::is_ssh_remote()
        && should_defer_history_for_runtime_identity(server_has_update, server_version.as_deref())
    {
        if auto_reload_loop_guard_tripped() {
            clear_auto_reload_loop_guard();
            crate::logging::warn(
                "Auto-reload suppressed after repeated reload attempts in a short window; attaching to current server",
            );
            app.push_display_message(DisplayMessage::system(
                        "⚠ Auto-reload suppressed after repeated reload attempts. Check for duplicate jcode installations on PATH or run `jcode server stop`.".to_string(),
                    ));
        } else {
            let client_detected_stale = server_release_is_older_than_client(
                server_version.as_deref(),
                &client_release_version(),
            );
            app.remote_server_version = server_version.clone();
            app.remote_server_short_name = server_name.clone();
            app.remote_server_icon = server_icon.clone();
            app.remote_server_has_update = server_has_update;
            app.pending_server_reload = true;
            // Remember the session the server told us about *before* bailing
            // out. We deliberately return below without assigning
            // `app.remote_session_id` (history stays deferred until after the
            // server reloads), but the client reload handoff still needs a
            // real session id to resume. Without this, the handoff falls back
            // to a freshly fabricated `ses_<ts>_<rand>` id that no store can
            // ever resolve, leaving the user at a "No session found matching
            // ..." shell prompt after an auto-update (issue #328).
            if !session_id.is_empty() {
                app.pending_reload_session_id = Some(session_id.to_owned());
            }
            app.clear_remote_startup_phase();
            if client_detected_stale {
                // The client independently measured the server's release as
                // older than its own. This covers both a pre-self-heal daemon
                // (server_has_update: None) AND a daemon that self-reports
                // "no update" because its own shared-server channel still
                // points at its old binary (the "current client, stale
                // server" report). Repair the channel client-side so the
                // forced reload below has a strictly-newer binary to exec
                // into instead of re-execing the same old build.
                match crate::build::repair_stale_shared_server_channel() {
                    Ok(crate::build::SharedServerRepair::Repaired { repaired_to, .. }) => {
                        crate::logging::info(&format!(
                            "stale-server repair: repointed shared-server channel to {} before reloading older server",
                            repaired_to
                        ));
                    }
                    Ok(crate::build::SharedServerRepair::AlreadyCurrent) => {}
                    Err(err) => {
                        crate::logging::warn(&format!(
                            "stale-server repair: failed to repoint shared-server channel: {}",
                            err
                        ));
                    }
                }
                app.set_status_notice(
                    "Connected server is an older release; reloading it before attach",
                );
                app.push_display_message(DisplayMessage::system(format!(
                        "ℹ Connected server is running an older release ({}) than this client ({}). Reloading it before applying session state. If reload does not take, run `jcode server stop` and relaunch. Set JCODE_ALLOW_SERVER_VERSION_MISMATCH=1 only for intentional compatibility testing.",
                        app.remote_server_version.as_deref().unwrap_or("unknown"),
                        jcode_build_meta::version(),
                    )));
            } else {
                app.set_status_notice(
                    "Server/runtime mismatch detected; reloading server before attach",
                );
                app.push_display_message(DisplayMessage::system(
                        "ℹ Connected server binary differs from the installed client channel. Reloading the server before applying remote session state. Set JCODE_ALLOW_SERVER_VERSION_MISMATCH=1 only for intentional compatibility testing."
                            .to_string(),
                    ));
            }
            app.update_terminal_title();
            return true;
        }
    } else {
        clear_auto_reload_loop_guard();
    }
    false
}
