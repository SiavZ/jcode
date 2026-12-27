// Purpose: Persist session recovery context, describe unfinished work and coordinate validated binary activation with the daemon.
// Invariants: Check source and authentication before activation, preserve rollback state and scope recovery to the intended session.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload/finished_member_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload/finished_member_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/repo_resolver_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// └── crates/jcode-app-core/src/tool/selfdev/working_dir_resolver_tests.rs
use super::*;
pub use jcode_selfdev_types::{
    EXECUTION_RETRY_PREFIX, INTERRUPTED_TURN_TAG, ReloadRecoveryDirective, interrupted_turn_id,
    same_interrupted_turn,
};

impl ReloadContext {
    fn sanitize_session_id(session_id: &str) -> String {
        session_id
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '_'
                }
            })
            .collect()
    }

    pub fn path_for_session(session_id: &str) -> Result<std::path::PathBuf> {
        let sanitized = Self::sanitize_session_id(session_id);
        Ok(storage::jcode_dir()?.join(format!("reload-context-{}.json", sanitized)))
    }

    fn legacy_path() -> Result<std::path::PathBuf> {
        Ok(storage::jcode_dir()?.join("reload-context.json"))
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path_for_session(&self.session_id)?;
        storage::write_json(&path, self)?;
        Ok(())
    }

    pub fn load() -> Result<Option<Self>> {
        let legacy = Self::legacy_path()?;
        if !legacy.exists() {
            return Ok(None);
        }
        let ctx: Self = storage::read_json(&legacy)?;
        let _ = std::fs::remove_file(&legacy);
        Ok(Some(ctx))
    }

    /// Peek at context for a specific session without consuming it.
    pub fn peek_for_session(session_id: &str) -> Result<Option<Self>> {
        let session_path = Self::path_for_session(session_id)?;
        if session_path.exists() {
            let ctx: Self = storage::read_json(&session_path)?;
            return Ok(Some(ctx));
        }

        let legacy = Self::legacy_path()?;
        if !legacy.exists() {
            return Ok(None);
        }

        let ctx: Self = storage::read_json(&legacy)?;
        if ctx.session_id == session_id {
            Ok(Some(ctx))
        } else {
            Ok(None)
        }
    }

    /// Load context only if it belongs to the given session; consumes on success.
    pub fn load_for_session(session_id: &str) -> Result<Option<Self>> {
        let session_path = Self::path_for_session(session_id)?;
        if session_path.exists() {
            let ctx: Self = storage::read_json(&session_path)?;
            let _ = std::fs::remove_file(&session_path);
            return Ok(Some(ctx));
        }

        let legacy = Self::legacy_path()?;
        if !legacy.exists() {
            return Ok(None);
        }

        let ctx: Self = storage::read_json(&legacy)?;
        if ctx.session_id == session_id {
            let _ = std::fs::remove_file(&legacy);
            Ok(Some(ctx))
        } else {
            Ok(None)
        }
    }

    fn task_info_suffix(&self) -> String {
        self.task_context
            .as_ref()
            .map(|task| format!("\nTask context: {}", task))
            .unwrap_or_default()
    }

    pub fn reconnect_notice_line(&self) -> String {
        format!("Reloaded with build {}", self.version_after)
    }

    pub fn continuation_message(
        &self,
        background_task_note: &str,
        restored_turns: Option<usize>,
    ) -> String {
        let task_info = self.task_info_suffix();
        let turns_note = restored_turns
            .map(|turns| format!("\nSession restored with {} turns.", turns))
            .unwrap_or_default();
        format!(
            "Reload complete. Resuming your task.\n\n\
             Continue the user's latest request from the last unfinished step, using the restored conversation and todo list. \
             The reload itself is complete, not the user's task. Do not stop to announce or summarize the reload, \
             and do not ask what to do next unless genuinely blocked.\n\n\
             Before retrying any interrupted tool call, check whether it already completed or is still running. \
             Do not repeat completed work or duplicate running background tasks. \
             Validate the new behavior when relevant, then finish the original request.\n\n\
             Build: {} → {}.{}{}{}",
            self.version_before, self.version_after, task_info, background_task_note, turns_note
        )
    }

    pub fn interrupted_session_continuation_message() -> String {
        "Your session was interrupted by a server reload while a tool was running. The tool was aborted and results may be incomplete. Continue exactly where you left off and do not ask the user what to do next.".to_string()
    }

    pub fn recovery_continuation_message(
        reload_ctx: Option<&Self>,
        background_task_note: &str,
        restored_turns: Option<usize>,
    ) -> String {
        reload_ctx
            .map(|ctx| ctx.continuation_message(background_task_note, restored_turns))
            .unwrap_or_else(Self::interrupted_session_continuation_message)
    }

    pub fn recovery_directive(
        reload_ctx: Option<&Self>,
        was_interrupted: bool,
        background_task_note: &str,
        restored_turns: Option<usize>,
    ) -> Option<ReloadRecoveryDirective> {
        if let Some(ctx) = reload_ctx {
            return Some(ReloadRecoveryDirective {
                reconnect_notice: Some(ctx.reconnect_notice_line()),
                continuation_message: ctx
                    .continuation_message(background_task_note, restored_turns),
                ..Default::default()
            });
        }

        if was_interrupted {
            return Some(ReloadRecoveryDirective {
                reconnect_notice: None,
                continuation_message: Self::interrupted_session_continuation_message(),
                ..Default::default()
            });
        }

        None
    }

    pub fn recovery_directive_for_session(
        session_id: &str,
        reload_ctx: Option<&Self>,
        was_interrupted: bool,
        restored_turns: Option<usize>,
    ) -> Option<ReloadRecoveryDirective> {
        // Every resume History asks this, and building the background-task
        // note scans the task and await state directories (up to ~200ms per
        // client during a reconnect storm).
        // Only the reload-context branch embeds the note.
        let note = if reload_ctx.is_some() {
            persisted_background_tasks_note(session_id)
        } else {
            String::new()
        };
        Self::recovery_directive(reload_ctx, was_interrupted, &note, restored_turns)
    }

    pub fn log_recovery_outcome(flow: &str, session_id: &str, outcome: &str, detail: &str) {
        crate::logging::info(&format!(
            "reload recovery flow={} session_id={} outcome={} detail={}",
            flow, session_id, outcome, detail
        ));
    }
}

pub fn persisted_background_tasks_note(session_id: &str) -> String {
    let mut notes = String::new();

    let tasks =
        crate::background::global().persisted_detached_running_tasks_for_session(session_id);
    if !tasks.is_empty() {
        let task_list = tasks
            .iter()
            .map(|task| format!("{} ({})", task.task_id, task.tool_name))
            .collect::<Vec<_>>()
            .join(", ");

        notes.push_str(&format!(
            "\nPersisted background task(s) for this session are still running: {}. Do not rerun those commands.\n{}",
            task_list,
            crate::tool::BACKGROUND_WAIT_GUIDANCE
        ));
    }

    // Background awaits auto-resume on the new server and report via
    // notify/wake, so they need no agent action. Only blocking awaits, whose
    // socket waiter dies with the old process, must be rerun by the agent.
    // Awaits whose members have all finished (session closed, crashed, or
    // gone) have nothing left to wait for, so they are not re-announced.
    let member_finished = |session_id: &str| -> bool {
        crate::session::Session::load(session_id)
            .map(|session| session_status_is_finished(&session.status))
            .unwrap_or(true)
    };
    let pending_awaits: Vec<_> = crate::server::pending_await_members_for_session(session_id)
        .into_iter()
        .filter(|state| !state.background)
        .filter(|state| {
            state.requested_ids.is_empty()
                || !state.requested_ids.iter().all(|id| member_finished(id))
        })
        .collect();
    if !pending_awaits.is_empty() {
        let await_list = pending_awaits
            .iter()
            .map(|state| {
                let watch = if state.requested_ids.is_empty() {
                    "entire swarm".to_string()
                } else {
                    state.requested_ids.join(", ")
                };
                let remaining_secs = state.remaining_timeout().as_secs();
                format!(
                    "{} -> [{}], {}s remaining",
                    watch,
                    state.target_status.join(", "),
                    remaining_secs
                )
            })
            .collect::<Vec<_>>()
            .join("; ");

        notes.push_str(&format!(
            "\nPersisted blocking `swarm await_members` wait(s) are still pending: {}. If you still need those coordination points after reload, rerun the same `swarm` call with action `await_members` to resume them with the remaining timeout instead of starting over. (Background awaits resume automatically and will notify you.)",
            await_list
        ));
    }

    notes
}

/// A session that can no longer reach `ready`/`completed` on its own, so an
/// await on it has nothing left to wait for.
fn session_status_is_finished(status: &crate::session::SessionStatus) -> bool {
    !matches!(
        status,
        crate::session::SessionStatus::Active
            | crate::session::SessionStatus::Reloaded
            | crate::session::SessionStatus::Compacted
            | crate::session::SessionStatus::RateLimited
    )
}

pub(super) fn resolve_selfdev_reload_repo_dir(
    working_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    resolve_selfdev_reload_repo_dir_from(build::get_repo_dir(), working_dir)
}

/// The session's own checkout wins, matching how `selfdev build` resolves it.
/// `primary` is derived from where the *running binary* was compiled, which
/// can be a different worktree. Preferring it made `build-reload` build in the
/// session repo and then publish another worktree's stale binary.
pub(super) fn resolve_selfdev_reload_repo_dir_from(
    primary: Option<std::path::PathBuf>,
    working_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    working_dir
        .and_then(build::find_repo_in_ancestors)
        .or(primary)
}

impl SelfDevTool {
    pub(super) async fn do_reload(
        &self,
        context: Option<String>,
        session_id: &str,
        execution_mode: ToolExecutionMode,
        working_dir: Option<&std::path::Path>,
        queued: Option<&BuildRequest>,
    ) -> Result<ToolOutput> {
        let test_mode = SelfDevTool::is_test_session();
        let repo_dir = resolve_selfdev_reload_repo_dir(working_dir)
            .ok_or_else(|| anyhow::anyhow!("Could not find jcode repository directory"))?;

        let version_before = jcode_build_meta::version().to_string();
        let hash = if test_mode {
            // Synthetic reloads must never publish activation state.
            "test-reload-hash".to_string()
        } else {
            if queued.is_none() && build::find_dev_binary(&repo_dir).is_none() {
                return Ok(ToolOutput::new(
                    "No binary found. Run 'jcode self-dev --build' first, then try reload again.",
                ));
            }
            let source = build::current_source_state(&repo_dir)?;
            // Keep the gate off the executor and outside the store lock.
            let (gate_repo, gate_source) = (repo_dir.clone(), source.clone());
            tokio::task::spawn_blocking(move || {
                build::run_auth_regression_gate_for_source(&gate_repo, &gate_source)
            })
            .await??;

            let _store_lock = jcode_build_support::acquire_build_store_lock()?;
            let (hash, previous_current_version) = if let Some(request) = queued {
                // Republishing here would lose the pre-build rollback target.
                request.reload_target(&source)?
            } else {
                let published = build::publish_local_current_build_for_source(&repo_dir, &source)?;
                (published.version, published.previous_current_version)
            };
            build::smoke_test_server_binary(&build::version_binary_path(&hash)?)?;
            let mut manifest = build::BuildManifest::load()?;
            manifest.canary = Some(hash.clone());
            manifest.canary_status = Some(build::CanaryStatus::Testing);
            manifest.set_pending_activation(build::PendingActivation {
                session_id: session_id.to_string(),
                new_version: hash.clone(),
                previous_current_version,
                previous_shared_server_version: build::read_shared_server_version()?,
                source_fingerprint: Some(source.fingerprint),
                requested_at: chrono::Utc::now(),
            })?;
            if let Err(error) = build::update_shared_server_symlink(&hash) {
                let _ = build::rollback_pending_activation_for_session(session_id);
                return Err(error);
            }
            hash
        };

        // Save reload context for continuation after restart
        let reload_ctx = ReloadContext {
            task_context: context,
            version_before,
            version_after: hash.clone(),
            session_id: session_id.to_string(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        };
        crate::logging::info(&format!(
            "Saving reload context to {:?}",
            ReloadContext::path_for_session(session_id)
        ));
        if let Err(e) = reload_ctx.save() {
            crate::logging::error(&format!("Failed to save reload context: {}", e));
            if !test_mode {
                let _ = build::rollback_pending_activation_for_session(session_id);
            }
            return Err(e);
        }
        crate::logging::info("Reload context saved successfully");

        // Signal the server via in-process channel (replaces filesystem-based rebuild-signal)
        let request_id =
            server::send_reload_signal(hash.clone(), Some(session_id.to_string()), true);
        crate::logging::info(&format!(
            "selfdev reload: request={} session_id={} hash={} execution_mode={:?}",
            request_id, session_id, hash, execution_mode
        ));

        let timeout = std::time::Duration::from_secs(SelfDevTool::reload_timeout_secs());
        let ack_wait_started = std::time::Instant::now();
        let ack = server::wait_for_reload_ack(&request_id, timeout)
            .await
            .map_err(|error| {
                if !test_mode {
                    let _ = build::rollback_pending_activation_for_session(session_id);
                }
                anyhow::anyhow!(
                    "Timed out waiting for the server to begin reload after {}s: {}. The reload signal may not have been picked up; check that the connected server is running a build with unified self-dev reload support and try restarting the shared server.",
                    timeout.as_secs(),
                    error
                )
            })?;

        crate::logging::info(&format!(
            "selfdev reload: acked request={} hash={} after {}ms state={}",
            ack.request_id,
            ack.hash,
            ack_wait_started.elapsed().as_millis(),
            server::reload_state_summary(std::time::Duration::from_secs(60))
        ));

        if let Some(refusal) = server::reload_refusal(&request_id) {
            // No restart comes, so nothing may report one later.
            if let Err(error) = ReloadContext::load_for_session(session_id) {
                crate::logging::warn(&format!("Refused reload kept its context: {error}"));
            }
            if !test_mode
                && let Err(error) = build::rollback_pending_activation_for_session(session_id)
            {
                crate::logging::warn(&format!("Refused reload kept its build active: {error}"));
            }
            anyhow::bail!("The server goes on without a reload: {refusal}");
        }

        match execution_mode {
            ToolExecutionMode::Direct => {
                if test_mode {
                    return Ok(ToolOutput::new(format!(
                        "Reload acknowledged for build {}. Server is restarting now.",
                        ack.hash
                    )));
                }
                match server::await_reload_handoff(&server::socket_path(), timeout).await {
                    server::ReloadWaitStatus::Ready => {
                        let _ = build::complete_pending_activation_for_session(session_id);
                        Ok(ToolOutput::new(format!(
                            "Reload completed successfully for build {}. Server reported ready.",
                            ack.hash
                        )))
                    }
                    server::ReloadWaitStatus::Failed(detail) => {
                        let _ = build::rollback_pending_activation_for_session(session_id);
                        Err(anyhow::anyhow!(
                            "Reload was acknowledged for build {}, but the replacement server failed before becoming ready on {}: {}; recent_state={}",
                            ack.hash,
                            server::socket_path().display(),
                            detail.unwrap_or_else(|| "unknown reload failure".to_string()),
                            server::reload_state_summary(std::time::Duration::from_secs(60))
                        ))
                    }
                    server::ReloadWaitStatus::Idle | server::ReloadWaitStatus::Waiting { .. } => {
                        let _ = build::rollback_pending_activation_for_session(session_id);
                        Err(anyhow::anyhow!(
                            "Reload was acknowledged for build {}, but readiness could not be confirmed within {}s.",
                            ack.hash,
                            timeout.as_secs()
                        ))
                    }
                }
            }
            ToolExecutionMode::AgentTurn => {
                // In normal agent turns the reload will intentionally terminate this
                // process shortly after the server acknowledges the request. Return a
                // tool result immediately so the harness can persist/deliver the tool
                // output before the process exits. Previously this branch waited to be
                // interrupted by shutdown; depending on timing, the process could exit
                // before the in-flight tool result reached the client, producing
                // "Tool output missing" even though reload succeeded.
                Ok(ToolOutput::new(format!(
                    "Reload initiated for build {}. Process restarting...",
                    ack.hash
                )))
            }
        }
    }
}

#[cfg(test)]
mod finished_member_tests;
