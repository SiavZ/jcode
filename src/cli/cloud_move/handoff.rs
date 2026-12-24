//! Purpose: Reattach the TUI after a cloud move, resume, or return.
//! Invariants: Reattachment clears inherited SSH and socket state. Only a fresh migration sets the continuation message and cloud environment session.
//! Outbound module/file tree:
//! src/cli/cloud_move/handoff.rs
//! ├── crates/jcode-base/src/platform.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-storage/src/session_lease.rs
//! ├── crates/jcode-tui/src/tui/app.rs
//! ├── external: anyhow [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! src/cli/cloud_move/handoff.rs
//! └── src/cli/cloud_move.rs

use crate::storage;
use anyhow::{Result, bail};
use std::process::Command;

static STASHED_HANDOFF: std::sync::Mutex<Option<crate::tui::CloudHandoff>> =
    std::sync::Mutex::new(None);

pub(crate) fn stash_handoff(handoff: crate::tui::CloudHandoff) {
    *STASHED_HANDOFF
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(handoff);
}

pub(crate) fn take_stashed_handoff() -> Option<crate::tui::CloudHandoff> {
    STASHED_HANDOFF
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

/// Replace this client with one attached where the session now lives.
pub(crate) fn exec_handoff(handoff: crate::tui::CloudHandoff) -> Result<()> {
    let mut command = handoff_command(handoff)?;
    let error = crate::platform::replace_process(&mut command);
    bail!("failed to reattach after cloud move: {error}")
}

fn handoff_command(handoff: crate::tui::CloudHandoff) -> Result<Command> {
    let exe = std::env::current_exe()?;
    let mut command = jcode_env::command(&exe);
    // Never inherit the previous SSH attach identity.
    for var in [
        "JCODE_SSH_REMOTE",
        "JCODE_SSH_BINARY",
        "JCODE_SSH_WORKING_DIR",
        "JCODE_SSH_SERVER_SOCKET",
        "JCODE_SSH_LOCAL_WORKING_DIR",
        "JCODE_SSH_LOCAL_IS_SOURCE",
        "JCODE_SSH_LAST_TRANSFER_AT",
        "JCODE_SSH_CONFIG",
        "JCODE_SOCKET",
        "JCODE_CLOUD_HANDOFF_PREVIEW_SESSION",
        "JCODE_CLOUD_ENV_SESSION",
        "JCODE_CLOUD_CONTINUE_MESSAGE",
    ] {
        command.env_remove(var);
    }
    let just_migrated = matches!(&handoff, crate::tui::CloudHandoff::Remote { .. });
    match handoff {
        crate::tui::CloudHandoff::Remote {
            session_id,
            host,
            working_dir,
        }
        | crate::tui::CloudHandoff::RemoteResume {
            session_id,
            host,
            working_dir,
        } => {
            command.arg("--ssh").arg(&host);
            if let Ok(binary) = jcode_env::var("JCODE_CLOUD_REMOTE_BINARY") {
                command.arg("--ssh-binary").arg(binary);
            }
            if let Some(dir) = working_dir {
                command.arg("--remote-working-dir").arg(&dir);
                command.env("JCODE_SSH_LOCAL_WORKING_DIR", &dir);
            }
            command.arg("--resume").arg(&session_id);
            // Only an explicit handoff may preview the matching local transcript.
            command.env("JCODE_CLOUD_HANDOFF_PREVIEW_SESSION", &session_id);
            if just_migrated {
                command.env("JCODE_CLOUD_ENV_SESSION", &session_id);
                command.env(
                    "JCODE_CLOUD_CONTINUE_MESSAGE",
                    "[jcode cloud] This session just moved to the cloud host. Read the migration notice above, verify the environment you need is here, then continue the task exactly where you left off.",
                );
            }
        }
        crate::tui::CloudHandoff::Local { session_id } => {
            if let Some(root) = storage::read_session_lease(&session_id).and_then(|l| l.repo_root) {
                command.current_dir(root);
            }
            command.arg("--resume").arg(&session_id);
        }
    }
    Ok(command)
}

#[cfg(test)]
mod resume_handoff_tests {
    use super::*;

    #[test]
    fn cloud_resume_handoff_does_not_continue_or_grant_local_resources() {
        let command = handoff_command(crate::tui::CloudHandoff::RemoteResume {
            session_id: "session_cloud_123".into(),
            host: "dev-cloud".into(),
            working_dir: Some("/workspace/project".into()),
        })
        .unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|pair| pair == ["--ssh", "dev-cloud"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--resume", "session_cloud_123"])
        );
        for name in [
            "JCODE_CLOUD_CONTINUE_MESSAGE",
            "JCODE_CLOUD_ENV_SESSION",
            "JCODE_SOCKET",
        ] {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_none())
            );
        }
    }

    #[test]
    fn cloud_migration_handoff_still_continues_the_moved_task() {
        let command = handoff_command(crate::tui::CloudHandoff::Remote {
            session_id: "session_cloud_123".into(),
            host: "dev-cloud".into(),
            working_dir: None,
        })
        .unwrap();
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == "JCODE_CLOUD_CONTINUE_MESSAGE" && value.is_some())
        );
    }
}
