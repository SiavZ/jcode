// Purpose: Route each jcode cloud subcommand to its operation and report the result.
// Invariants: Preparing a host reads no transcript and copies no credentials.
// Outbound module/file tree:
// src/cli/cloud_move/cli.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── src/cli/args.rs
// ├── src/cli/cloud_diagnostics.rs
// ├── src/cli/cloud_env.rs
// ├── src/cli/cloud_ephemeral.rs
// ├── src/cli/cloud_group.rs
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_move.rs
// ├── src/cli/cloud_replace.rs
// ├── src/cli/cloud_runtime.rs
// └── src/cli/cloud_session_ops.rs
use anyhow::{Context, Result, bail};

use super::{
    MergeOutcome, SNAPSHOT_REF_PREFIX, Target, away_host, complete_return, diagnostics,
    environment, group, install_session, ops, replace, return_state_path, run_activate,
    run_credentials, run_export, run_migrate, run_move, run_receive, run_return,
    run_router_credentials, run_where, step, write_return_state,
};
use crate::{session, storage};

/// Prepare only the destination. In particular, do not read the transcript,
/// snapshot the repository, copy credentials, or change session ownership.
/// This may safely run while the source agent is still working.
pub(super) fn prepare_host(target: &Target) -> Result<String> {
    let host = target.resolve_host()?;
    step(
        "prepare",
        "preparing destination while the current turn continues",
    );
    target.preflight(&host)?;
    step(
        "ready",
        "destination ready; waiting for a safe turn boundary",
    );
    Ok(host)
}

pub(crate) fn run_cli(command: super::super::args::CloudCommand) -> Result<()> {
    use super::super::args::CloudCommand as C;
    let target_of = |t: super::super::args::CloudMoveTarget| Target {
        host: t.host,
        remote_binary: t.remote_binary,
        transport: t
            .transport
            .or_else(|| jcode_env::var("JCODE_CLOUD_TRANSPORT").ok())
            .filter(|s| !s.trim().is_empty()),
    };
    match command {
        C::Fork {
            session,
            prompt,
            target,
            json,
        } => ops::fork(
            session.as_deref(),
            prompt.as_deref(),
            &target_of(target),
            json,
        ),
        C::Send {
            session,
            message,
            json,
        } => ops::send(&session, &message, json),
        C::Status {
            session,
            messages,
            json,
        } => ops::status(&session, messages, json),
        C::Wait {
            session,
            timeout,
            messages,
            json,
        } => {
            let result = ops::wait(&session, timeout, messages, json);
            if result
                .as_ref()
                .err()
                .is_some_and(|error| error.downcast_ref::<ops::WaitTimeout>().is_some())
            {
                std::process::exit(2);
            }
            result
        }
        C::Logs { session, lines } => ops::logs(&session, lines),
        C::Problems { limit, json } => diagnostics::problems(limit, json),
        C::Doctor { target, json } => diagnostics::doctor(&target_of(target), json),
        C::Inspect {
            session,
            messages,
            log_lines,
        } => ops::inspect(&session, messages, log_lines),
        C::RunDetached { session, message } => ops::run_detached(&session, &message),
        C::GroupProtocol => {
            println!("{}", serde_json::json!({ "version": 1 }));
            Ok(())
        }
        C::Replace {
            target,
            yes,
            dry_run,
            json,
        } => replace::run(&target_of(target), yes, dry_run, json),
        C::ReplaceReceive { dry_run } => replace::receive(dry_run),
        C::Env { action } => environment::run_cli(action),
        C::Ephemeral { action } => super::super::cloud_ephemeral::run_cli(action),
        C::Runtime { action } => super::super::cloud_runtime::run_cli(action),
        C::Sessions { .. } => unreachable!("handled by the cloud sessions dispatcher"),
        C::Prepare { target, json } => {
            let host = prepare_host(&target_of(target))?;
            if json {
                println!("{}", serde_json::json!({ "host": host }));
            } else {
                println!("Cloud host `{host}` is ready. No session was moved.");
            }
            Ok(())
        }
        C::Move {
            session,
            include_sessions,
            session_only,
            target,
            allow_active,
            dry_run,
            attach,
            json,
        } => {
            let target = target_of(target);
            let report = if session_only {
                run_move(session.as_deref(), &target, allow_active, dry_run)?
            } else {
                run_migrate(
                    session.as_deref(),
                    &target,
                    allow_active,
                    dry_run,
                    &include_sessions,
                )?
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else if report.dry_run {
                println!(
                    "Dry run OK: {} verified on `{}` (epoch {}). Ownership unchanged.",
                    report.session_id, report.host, report.epoch
                );
            } else {
                println!(
                    "Moved {} to `{}`.\n  Attach: {}",
                    report.session_id, report.host, report.attach_command
                );
                if let Some(command) = &report.return_command {
                    println!("  Bring it back: {command}");
                }
            }
            if !json && let Some(reason) = &report.return_unavailable {
                println!("Group members: {}. {reason}", report.members.join(", "));
            }
            if attach && !report.dry_run {
                exec_attach(
                    &report.session_id,
                    &report.host,
                    report.repo_root.as_deref(),
                    &target,
                )?;
            }
            Ok(())
        }
        C::Return {
            session,
            target,
            refs_only,
            keep_local_auth,
            attach,
            json,
        } => {
            let report = run_return(
                session.as_deref(),
                &target_of(target),
                refs_only,
                keep_local_auth,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let merge = match &report.merge {
                    MergeOutcome::NoRepo => "no repository".to_string(),
                    MergeOutcome::Unchanged => "no code changes on the cloud side".to_string(),
                    MergeOutcome::RefsOnly { cloud_snapshot } => format!(
                        "cloud work fetched to {SNAPSHOT_REF_PREFIX}/{}/cloud ({}) and not merged",
                        report.session_id,
                        &cloud_snapshot[..12.min(cloud_snapshot.len())]
                    ),
                    MergeOutcome::Applied { head, .. } => format!(
                        "cloud work merged into your checkout (HEAD {})",
                        &head[..12.min(head.len())]
                    ),
                    MergeOutcome::Conflicts { files, .. } => format!(
                        "CONFLICTS, working tree untouched. Cloud work is at {SNAPSHOT_REF_PREFIX}/{}/cloud. Conflicting files: {}",
                        report.session_id,
                        files.join(", ")
                    ),
                };
                println!(
                    "Returned {} from `{}` ({} messages). Code: {merge}.\n  Resume: jcode --resume {}",
                    report.session_id, report.host, report.messages, report.session_id
                );
            }
            if attach {
                let exe = std::env::current_exe()?;
                let mut command = jcode_env::command(exe);
                command.arg("--resume").arg(&report.session_id);
                let error = crate::platform::replace_process(&mut command);
                bail!("failed to resume locally: {error}");
            }
            Ok(())
        }
        C::Where { session, json } => {
            let entries = run_where(session.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else if entries.is_empty() {
                println!("No moved sessions.");
            } else {
                for entry in entries {
                    println!(
                        "{}  {}  epoch {}{}{}",
                        entry.session_id,
                        entry.location,
                        entry.epoch,
                        entry
                            .repo_root
                            .map(|r| format!("  {r}"))
                            .unwrap_or_default(),
                        entry
                            .local_ahead_of_sync
                            .filter(|n| *n > 0)
                            .map(|n| format!("  (local is {n} commit(s) ahead)"))
                            .unwrap_or_default()
                    );
                }
            }
            Ok(())
        }
        C::Attach { session } => {
            let (id, host) = away_host(session.as_deref())?;
            let root = storage::read_session_lease(&id).and_then(|l| l.repo_root);
            exec_attach(&id, &host, root.as_deref(), &Target::default())
        }
        C::Machine { action } => {
            use super::super::args::CloudMachineAction as A;
            let reply = match action {
                A::PrepareSsh => return super::super::cloud_managed::prepare_ssh(),
                A::Status => super::super::cloud_managed::status()?,
                A::Wake => super::super::cloud_managed::connect(&mut |m| eprintln!("{m}"))?,
                A::Stop => super::super::cloud_managed::stop()?,
            };
            println!("{}", super::super::cloud_managed::describe(&reply));
            Ok(())
        }
        C::Proxy => super::super::cloud_managed::run_proxy(),
        C::Credentials {
            provider,
            account,
            export,
            expected_pin,
        } => run_credentials(provider, &account, export, expected_pin.as_deref()),
        C::RouterCredentials => run_router_credentials(),
        C::Receive { dry_run, .. } => run_receive(dry_run),
        C::Activate { session, epoch } => run_activate(&session, epoch),
        C::Export {
            session,
            epoch,
            require_completion,
        } => run_export(&session, epoch, require_completion),
        C::CompleteReturn { session, epoch } => complete_return(&session, epoch),
        C::CancelReturn { session, epoch } => {
            group::reject_member_return(&session)?;
            let _migration_lock = group::lock_sessions(std::slice::from_ref(&session))?;
            let lease =
                storage::read_session_lease(&session).context("missing cloud session lease")?;
            let cancelled = return_state_path(&session, epoch, "cancelled")?;
            if lease.epoch == epoch && lease.is_here() && cancelled.try_exists()? {
                return Ok(());
            }
            if lease.epoch != epoch || lease.away_host.as_deref() != Some("return-pending") {
                bail!("cloud return can no longer be cancelled");
            }
            let mut sess = session::Session::load(&session)?;
            sess.migration_epoch = epoch;
            let empty = tempfile::tempdir()?;
            install_session(&sess, empty.path())?;
            // Cancellation is serialized with export. Discard the old snapshot
            // before restoring ownership so a later return includes new work.
            let archive = return_state_path(&session, epoch, "export.tar")?;
            if archive.try_exists()? {
                std::fs::remove_file(archive)?;
            }
            write_return_state(&cancelled, b"1")?;
            group::write_lease(&storage::SessionLease {
                away_host: None,
                ..lease
            })
        }
    }
}

/// Replace this process with a native SSH attach to the cloud session.
fn exec_attach(
    session_id: &str,
    host: &str,
    repo_root: Option<&str>,
    target: &Target,
) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut command = jcode_env::command(exe);
    command.arg("--ssh").arg(host);
    command.arg("--ssh-binary").arg(target.remote_binary());
    if let Some(root) = repo_root {
        command.arg("--remote-working-dir").arg(root);
        command.env("JCODE_SSH_LOCAL_WORKING_DIR", root);
    }
    command.arg("--resume").arg(session_id);
    // The bridge still validates the original local lease and expiry. Attaching
    // does not create a new grant or extend the time granted by the migration.
    command.env("JCODE_CLOUD_ENV_SESSION", session_id);
    let error = crate::platform::replace_process(&mut command);
    bail!("failed to attach to `{host}`: {error}")
}
