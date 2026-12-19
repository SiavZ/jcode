//! `/cloud` moves a session and its swarm. `/local` returns ungrouped sessions.
//!
//! The heavy lifting is the `jcode cloud move|return` CLI. The TUI only runs it
//! for the current session between turns, surfaces the result in the chat, and
//! then reattaches at the new location (SSH attach for `/cloud`, local resume
//! for `/local`). An uncertain group activation keeps source sessions fenced
//! until the same move is retried, rather than risking two active owners.
//!
//! Mid-turn requests replace one pending destination. Only host preparation may
//! run during a turn: it does not snapshot the session or migrate a process.
//! Move/return waits for idle and no staged turn. Status preserves the pending
//! request. Cancellation drops it but does not kill an already-running child.
//! Preparation results belong to the exact request, never its replacement.
//! Unsent composer/queue state refuses acceptance and cancels a pending request
//! at dispatch. A changed active session also cancels it. Canceled host-only
//! preparation does not prevent continued work in the original session.

#[path = "commands_cloud_failure_details.rs"]
mod failure_details;
use failure_details::{cloud_failure_details, cloud_failure_reason};

use super::{App, CloudHandoff, DisplayMessage};
#[path = "commands_cloud_completion.rs"]
mod completion;
use completion::finish_cloud_command;
mod request;
pub(super) use request::*;
mod handoff;
mod progress;
use progress::*;
mod failure;
pub(super) use failure::*;
mod job;
pub(super) use job::{CloudCommand, CloudEvent};
pub(in crate::tui) use job::{CloudJob, PendingCloudHandoff};

fn start_cloud_command(
    app: &mut App,
    command: CloudCommand,
    trimmed: &str,
    session_id: &str,
    carried: Option<(usize, Vec<String>)>,
) -> bool {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            if matches!(command, CloudCommand::Prepare { .. }) {
                app.pending_cloud_handoff = None;
            }
            show_cloud_failure(
                app,
                trimmed,
                session_id,
                None,
                &format!("Cannot locate the jcode binary: {error}"),
            );
            return true;
        }
    };
    let mut cmd = jcode_env::command(exe);
    cmd.arg("--no-update").arg("cloud");
    match &command {
        CloudCommand::Move { host } | CloudCommand::MoveSelected { host, .. } => {
            cmd.args(["move", "--json", "--session", session_id]);
            if let Some(host) = host {
                cmd.args(["--host", host]);
            }
            if let CloudCommand::MoveSelected {
                include_sessions,
                session_only,
                dry_run,
                ..
            } = &command
            {
                for session in include_sessions {
                    cmd.args(["--include-session", session]);
                }
                if *session_only {
                    cmd.arg("--session-only");
                }
                if *dry_run {
                    cmd.arg("--dry-run");
                }
            }
        }
        CloudCommand::Return => {
            cmd.args(["return", "--json", "--session", session_id]);
        }
        CloudCommand::Prepare { host } => {
            cmd.args(["prepare", "--json"]);
            if let Some(host) = host {
                cmd.args(["--host", host]);
            }
        }
        CloudCommand::Replace { host, yes, dry_run } => {
            let cwd = super::commands::active_working_dir(app).or_else(|| {
                if app.is_remote {
                    return None;
                }
                match std::env::current_dir() {
                    Ok(cwd) => Some(cwd),
                    Err(error) => {
                        crate::logging::warn(&format!(
                            "Cannot resolve local directory for cloud replacement: {error}"
                        ));
                        None
                    }
                }
            });
            let Some(cwd) = cwd.filter(|path| path.is_dir()) else {
                app.push_display_message(DisplayMessage::error(
                    "Cannot replace cloud code: this session's local working directory is unavailable.",
                ));
                return true;
            };
            configure_replacement(&mut cmd, host.as_deref(), *yes, *dry_run, &cwd);
        }
        CloudCommand::ReplaceUsage | CloudCommand::MoveUsage => {
            unreachable!("usage does not spawn")
        }
        CloudCommand::Cancel => unreachable!("cancel does not spawn"),
        CloudCommand::Where => {
            cmd.args(["where", "--session", session_id]);
        }
        CloudCommand::Reload { force } => {
            cmd.args(["runtime", "reload"]);
            if *force {
                cmd.arg("--force");
            }
        }
    }
    if app.cloud_job.is_some() {
        app.push_display_message(DisplayMessage::error(
            "A cloud move is already in progress.".to_string(),
        ));
        return true;
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            if matches!(command, CloudCommand::Prepare { .. }) {
                app.pending_cloud_handoff = None;
            }
            show_cloud_failure(
                app,
                trimmed,
                session_id,
                None,
                &format!("Failed to run jcode cloud: {error}"),
            );
            return true;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let stderr = child.stderr.take();
    let progress_tx = tx.clone();
    let stderr_reader = std::thread::spawn(move || {
        use std::io::BufRead;
        let mut collected = String::new();
        if let Some(stderr) = stderr {
            for line in std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
            {
                if let Some(rest) = line.strip_prefix("[cloud ") {
                    let detail = rest.split_once("] ").map(|(_, d)| d).unwrap_or(rest);
                    if progress_tx
                        .send(CloudEvent::Progress(detail.to_string()))
                        .is_err()
                    {
                        crate::logging::debug("Cloud command progress receiver closed");
                    }
                }
                collected.push_str(&line);
                collected.push('\n');
            }
        }
        let _ = progress_tx.send(CloudEvent::Stderr(collected));
    });
    let mobile_resume = (trimmed == "/mobile" && !matches!(command, CloudCommand::Prepare { .. }))
        .then(|| {
            (
                session_id.to_string(),
                app.session.display_title().map(str::to_string),
            )
        });
    let mobile_requires_move_report = matches!(command, CloudCommand::Move { .. });
    std::thread::spawn(move || {
        let output = child.wait_with_output();
        let _ = stderr_reader.join();
        if let Some((session_id, title)) = mobile_resume
            && let Ok(output) = &output
            && output.status.success()
            && (!mobile_requires_move_report
                || serde_json::from_slice::<serde_json::Value>(&output.stdout)
                    .is_ok_and(|report| report["host"].as_str() == Some("jcode-cloud")))
        {
            // Wait before handing off/exec: otherwise the old process can exit
            // before an asynchronous push request reaches the control plane.
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| {
                    runtime.block_on(crate::mobile_push::request_mobile_resume(
                        &session_id,
                        title.as_deref(),
                    ))
                });
            let result = result.map_err(|error| format!(
                    "Session is on cloud, but mobile push failed: {error}. Open the app and select this session, or retry /mobile."
                ));
            let _ = tx.send(CloudEvent::MobilePushResult(result));
        }
        let _ = tx.send(CloudEvent::Done(output.map_err(|e| e.to_string())));
    });
    let carried = carried.filter(|(index, _)| *index < app.display_messages.len());
    let (progress_message, steps) = match carried {
        Some((index, steps)) => {
            let index = app.move_display_message_to_end(index);
            app.replace_display_message_content(index, render_cloud_steps(&steps, 0, None));
            (index, steps)
        }
        None => {
            let index = app.display_messages.len();
            let steps = vec!["Starting cloud command".to_string()];
            app.push_display_message(
                DisplayMessage::system(render_cloud_steps(&steps, 0, None))
                    .with_title("Cloud transfer"),
            );
            (index, steps)
        }
    };
    app.cloud_job = Some(CloudJob {
        progress_message,
        steps,
        started: std::time::Instant::now(),
        frame: 0,
        command: command.clone(),
        trimmed: trimmed.to_string(),
        session_id: session_id.to_string(),
        rx,
        stderr: String::new(),
        preparation_for: app
            .pending_cloud_handoff
            .clone()
            .filter(|_| matches!(command, CloudCommand::Prepare { .. })),
    });
    true
}

fn configure_replacement(
    cmd: &mut std::process::Command,
    host: Option<&str>,
    yes: bool,
    dry_run: bool,
    cwd: &std::path::Path,
) {
    cmd.args(["replace", "--json"]).current_dir(cwd);
    if yes {
        cmd.arg("--yes");
    }
    if dry_run {
        cmd.arg("--dry-run");
    }
    if let Some(host) = host {
        cmd.args(["--host", host]);
    }
}

impl App {
    pub(super) fn poll_cloud_job(&mut self) -> bool {
        if self.cloud_job.is_none()
            && !self.should_quit
            && let Some(pending) = self.pending_cloud_handoff.as_ref()
            && !pending.prepared
            && let CloudCommand::Move { host } | CloudCommand::MoveSelected { host, .. } =
                &pending.command
        {
            let command = CloudCommand::Prepare { host: host.clone() };
            let trimmed = pending.trimmed.clone();
            let session_id = pending.session_id.clone();
            return start_cloud_command(self, command, &trimmed, &session_id, None);
        }
        if self.cloud_handoff_draining_reminders()
            && !self.is_processing
            && !self.pending_turn
            && !self.pending_queued_dispatch
        {
            // Deliver reminders that arrived while the handoff waited, then
            // move once the agent has seen them.
            self.pending_queued_dispatch = true;
            return true;
        }
        self.interrupt_turn_for_ready_handoff();
        let had_pending = self.pending_cloud_handoff.is_some();
        if let Some(pending) = self.take_ready_cloud_handoff() {
            return start_cloud_command(
                self,
                pending.command,
                &pending.trimmed,
                &pending.session_id,
                pending.progress.clone(),
            );
        }
        let Some(job) = self.cloud_job.as_mut() else {
            return had_pending && self.pending_cloud_handoff.is_none();
        };
        let mut redraw = false;
        let mut done = None;
        let mut mobile_push_result = None;
        while let Ok(event) = job.rx.try_recv() {
            match event {
                CloudEvent::Progress(text) => {
                    push_cloud_step(&mut job.steps, text);
                    redraw = true;
                }
                CloudEvent::Stderr(text) => job.stderr = text,
                CloudEvent::MobilePushResult(result) => {
                    mobile_push_result = Some(result);
                    redraw = true;
                }
                CloudEvent::Done(result) => {
                    done = Some(result);
                    break;
                }
            }
        }
        let frame = (job.started.elapsed().as_millis() / 100) as usize;
        redraw |= frame != job.frame;
        job.frame = frame;
        let finished = done
            .as_ref()
            .map(|result| result.as_ref().is_ok_and(|output| output.status.success()));
        let content = render_cloud_steps(&job.steps, frame, finished);
        if redraw || done.is_some() {
            // Keep the live checklist next to the composer instead of leaving
            // it stranded above output that arrived while the turn continued.
            let old_index = job.progress_message;
            let index = self.move_display_message_to_end(old_index);
            if let Some(job) = self.cloud_job.as_mut() {
                job.progress_message = index;
            }
        }
        let Some(job) = self.cloud_job.as_ref() else {
            return redraw;
        };
        let index = job.progress_message;
        if redraw || done.is_some() {
            self.replace_display_message_content(index, content);
        }
        if let Some(result) = mobile_push_result {
            self.push_display_message(match result {
                Ok(message) => DisplayMessage::system(message),
                Err(error) => DisplayMessage::error(error),
            });
        }
        let Some(result) = done else {
            return redraw;
        };
        // Done is sent only after the stderr reader has joined, so every
        // progress event and diagnostic has already been drained above.
        let job = self.cloud_job.take().expect("cloud job present");
        match result {
            Ok(output) => finish_cloud_command(self, job, output),
            Err(error) => {
                if job.preparation_for.as_ref() == self.pending_cloud_handoff.as_ref() {
                    self.pending_cloud_handoff = None;
                }
                show_cloud_failure(
                    self,
                    &job.trimmed,
                    &job.session_id,
                    None,
                    &format!("Failed to run jcode cloud: {error}\n{}", job.stderr),
                );
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "commands_cloud_tests.rs"]
mod tests;
