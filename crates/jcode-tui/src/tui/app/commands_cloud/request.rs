// Purpose: Parse /cloud, /mobile and /local commands and validate, cancel or queue the handoff request before any child process starts.
// Invariants: Moves and returns are queued for the next idle tick rather than started inline, and unsent composer or queue work refuses the handoff without removing it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: std [runtime]
use super::*;

pub(in crate::tui::app) fn parse_cloud_command(trimmed: &str) -> Option<CloudCommand> {
    let mut words = trimmed.split_whitespace();
    match words.next()? {
        "/mobile" => Some(match words.next() {
            None => CloudCommand::Move {
                host: Some("jcode-cloud".into()),
            },
            Some("cancel") if words.next().is_none() => CloudCommand::Cancel,
            _ => CloudCommand::MoveUsage,
        }),
        "/cloud" => match words.next() {
            None => Some(CloudCommand::Move { host: None }),
            Some("cancel") => Some(CloudCommand::Cancel),
            Some("status") | Some("where") => Some(CloudCommand::Where),
            Some("back") | Some("return") => Some(CloudCommand::Return),
            Some("reload") => match (words.next(), words.next()) {
                (None, _) => Some(CloudCommand::Reload { force: false }),
                (Some("--force"), None) => Some(CloudCommand::Reload { force: true }),
                _ => Some(CloudCommand::MoveUsage),
            },
            Some("replace") => {
                let (mut host, mut yes, mut dry_run) = (None, false, false);
                while let Some(word) = words.next() {
                    match word {
                        "--yes" if !yes => yes = true,
                        "--dry-run" if !dry_run => dry_run = true,
                        "--host" if host.is_none() => {
                            let Some(value) = words.next().filter(|s| !s.starts_with('-')) else {
                                return Some(CloudCommand::ReplaceUsage);
                            };
                            host = Some(value.to_string());
                        }
                        _ => return Some(CloudCommand::ReplaceUsage),
                    }
                }
                Some(if yes || dry_run {
                    CloudCommand::Replace { host, yes, dry_run }
                } else {
                    CloudCommand::ReplaceUsage
                })
            }
            Some(first) => Some(parse_move_options(first, words)),
        },
        "/local" => Some(if words.next() == Some("cancel") {
            CloudCommand::Cancel
        } else {
            CloudCommand::Return
        }),
        _ => None,
    }
}

fn parse_move_options<'a>(first: &'a str, words: impl Iterator<Item = &'a str>) -> CloudCommand {
    let mut words = std::iter::once(first).chain(words);
    let (mut host, mut include_sessions, mut session_only, mut dry_run) =
        (None, Vec::new(), false, false);
    while let Some(word) = words.next() {
        match word {
            "--host" if host.is_none() => {
                let Some(value) = words.next().filter(|s| !s.starts_with('-')) else {
                    return CloudCommand::MoveUsage;
                };
                host = Some(value.to_string());
            }
            "--include-session" => {
                let Some(value) = words.next().filter(|s| !s.starts_with('-')) else {
                    return CloudCommand::MoveUsage;
                };
                if include_sessions.iter().any(|id| id == value) {
                    return CloudCommand::MoveUsage;
                }
                include_sessions.push(value.to_string());
            }
            "--session-only" if !session_only => session_only = true,
            "--dry-run" if !dry_run => dry_run = true,
            value if !value.starts_with('-') && host.is_none() => host = Some(value.to_string()),
            _ => return CloudCommand::MoveUsage,
        }
    }
    if session_only && !include_sessions.is_empty() {
        return CloudCommand::MoveUsage;
    }
    if include_sessions.is_empty() && !session_only && !dry_run {
        CloudCommand::Move { host }
    } else {
        CloudCommand::MoveSelected {
            host,
            include_sessions,
            session_only,
            dry_run,
        }
    }
}

/// Validate before a submit path consumes the composer or its attachments.
pub(in crate::tui::app) fn check_cloud_handoff_input(app: &mut App, trimmed: &str) -> bool {
    if !matches!(
        parse_cloud_command(trimmed),
        Some(CloudCommand::Move { .. } | CloudCommand::MoveSelected { .. } | CloudCommand::Return)
    ) {
        return true;
    }
    if app.has_unsent_handoff_work(Some(trimmed)) {
        app.push_display_message(DisplayMessage::error(
            format!("Cloud handoff not queued: {} would be lost. Send or save that work, then retry /cloud or /local. Nothing was removed.", app.unsent_handoff_work(Some(trimmed)).join(", ")),
        ));
        return false;
    }
    true
}

/// Run a `/cloud` family command. Returns true when handled.
pub(in crate::tui::app) fn handle_cloud_command(
    app: &mut App,
    trimmed: &str,
    session_id: &str,
) -> bool {
    let Some(mut command) = parse_cloud_command(trimmed) else {
        return false;
    };
    if trimmed == "/mobile" {
        if crate::subscription_catalog::configured_api_key().is_none() {
            app.push_display_message(DisplayMessage::error(
                "Sign in first with `/login jcode`, then retry /mobile. The same Jcode account must be signed in to the mobile app.",
            ));
            return true;
        }
        // A cloud-attached TUI runs locally, so also inspect its SSH target.
        if crate::mobile_sync::session_source() == "cloud"
            || jcode_env::var("JCODE_SSH_REMOTE").as_deref() == Ok("jcode-cloud")
            || crate::storage::read_session_lease(session_id)
                .is_some_and(|lease| lease.away_host.as_deref() == Some("jcode-cloud"))
        {
            command = CloudCommand::Where;
        }
    }
    if command == CloudCommand::MoveUsage {
        app.push_display_message(DisplayMessage::system(
            if trimmed.starts_with("/mobile") {
                "Usage: /mobile or /mobile cancel. Moves this session and its swarm to Jcode Cloud, then sends a notification to your app."
            } else {
                "Usage: /cloud [host] [--include-session <id> ...] [--dry-run]. Your swarm moves together. Swarms and groups created with --include-session cannot return with /local. Use --session-only to move just this session."
            },
        ));
        return true;
    }
    if command == CloudCommand::ReplaceUsage {
        app.push_display_message(DisplayMessage::system(
            "Preview with /cloud replace --dry-run, then apply with /cloud replace --yes. Optional: --host <ssh-alias>. Replaces cloud code with local working files, saves a backup, and keeps this session here.",
        ));
        return true;
    }
    if matches!(command, CloudCommand::Replace { .. }) && crate::tui::is_ssh_remote() {
        app.push_display_message(DisplayMessage::error(
            "Run /cloud replace from your local session. Use /local to return from the cloud first.".to_string(),
        ));
        return true;
    }
    if trimmed != "/mobile" && managed_cloud_account_missing(&command) {
        // Nothing is queued: a signed-out move can only fail after the host
        // preparation child starts, with a shell-oriented error.
        show_cloud_account_guidance(app, CloudAccountIssue::SignedOut);
        return true;
    }
    if command == CloudCommand::Cancel {
        let canceled_recovery = app.has_pending_cloud_recovery();
        if canceled_recovery {
            app.cloud_recovery_auto_pending = false;
        }
        let message = if app.pending_cloud_handoff.take().is_some() {
            "Pending cloud handoff canceled."
        } else if app.cloud_job.is_some() {
            "A cloud command is already running and cannot be canceled here."
        } else if canceled_recovery {
            "Pending cloud diagnosis canceled. Diagnostics remain available for your next message."
        } else {
            "No pending cloud handoff."
        };
        app.push_display_message(DisplayMessage::system(message));
        return true;
    }
    if app
        .cloud_job
        .as_ref()
        .is_some_and(|job| !matches!(job.command, CloudCommand::Prepare { .. }))
    {
        app.push_display_message(DisplayMessage::error(
            "A cloud command is already in progress.".to_string(),
        ));
        return true;
    }
    if command == CloudCommand::Where
        && let Some(pending) = app.pending_cloud_handoff.as_ref()
    {
        app.push_display_message(DisplayMessage::system(format!(
            "Pending handoff: {} (session {}). Starts as soon as the host is ready. Use /cloud cancel to cancel.",
            pending.trimmed, pending.session_id
        )));
        return true;
    }
    if !matches!(command, CloudCommand::Where | CloudCommand::Reload { .. }) {
        if !check_cloud_handoff_input(app, trimmed) {
            return true;
        }
        // Only an explicit TUI command re-arms diagnosis. Agent-side CLI
        // attempts cannot reset this guard and create an autonomous loop.
        app.cloud_recovery_auto_attempted
            .remove(&(session_id.to_string(), trimmed.to_string()));
        app.pending_cloud_handoff = Some(PendingCloudHandoff {
            command,
            trimmed: trimmed.to_string(),
            session_id: session_id.to_string(),
            request_id: next_request_id(),
            prepared: false,
            progress: None,
        });
        let message = match app.pending_cloud_handoff.as_ref().map(|p| &p.command) {
            Some(
                CloudCommand::MoveSelected { dry_run: true, .. }
                | CloudCommand::Replace { dry_run: true, .. },
            ) => {
                "Cloud preview queued for the next idle turn boundary. Nothing will move. Use /cloud cancel to cancel."
            }
            Some(CloudCommand::Replace { .. }) => {
                "Cloud repository replacement queued for the next idle turn boundary. This session stays here. Use /cloud cancel to cancel."
            }
            _ => {
                "Cloud handoff queued. The current turn continues while the host gets ready, then the transfer starts right away. Use /cloud cancel to cancel."
            }
        };
        app.push_display_message(DisplayMessage::system(message));
        // A queued-command dispatcher may still be restoring the composer draft.
        // Only the next tick may prepare or transfer, after that state is visible.
        return true;
    }
    start_cloud_command(app, command, trimmed, session_id, None)
}

pub(super) fn next_request_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
