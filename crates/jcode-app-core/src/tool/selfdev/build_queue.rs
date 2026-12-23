// Purpose: Queue, deduplicate and cancel builds while tracking attached watchers and background delivery.
// Invariants: Scope deduplication to the requested worktree and source, and persist request identity before spawning.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// └── crates/jcode-app-core/src/tool/selfdev/mod.rs
use super::*;

impl SelfDevTool {
    pub(super) async fn do_build(
        &self,
        reason: Option<String>,
        release_notes: Option<String>,
        target: Option<String>,
        notify: Option<bool>,
        wake: Option<bool>,
        ctx: &ToolContext,
    ) -> Result<ToolOutput> {
        let reason = reason
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "selfdev build".to_string());
        let release_notes = release_notes
            .map(|notes| notes.trim().to_owned())
            .filter(|notes| !notes.is_empty());
        let repo_dir =
            SelfDevTool::resolve_repo_dir(ctx.working_dir.as_deref()).ok_or_else(|| {
                anyhow::anyhow!("Could not find the jcode repository directory for selfdev build")
            })?;

        let requested_source = SelfDevTool::requested_source_state(&repo_dir)?;
        let target = build::SelfDevBuildTarget::parse(target.as_deref())?;
        let command = SelfDevTool::build_command(&repo_dir, target);
        let dedupe_key = SelfDevTool::build_dedupe_key(&requested_source, &command);
        let blocker = SelfDevTool::newest_active_request(&requested_source.worktree_scope)?;
        let duplicate =
            BuildRequest::find_duplicate_pending(&requested_source.worktree_scope, &dedupe_key)?;
        let (session_short_name, session_title) = SelfDevTool::load_session_labels(&ctx.session_id);
        let request_id = SelfDevTool::next_request_id();
        let wake = wake.unwrap_or(true);
        let notify = notify.unwrap_or(true) || wake;

        if let Some(existing) = duplicate {
            let mut request = BuildRequest {
                request_id: request_id.clone(),
                background_task_id: None,
                session_id: ctx.session_id.clone(),
                session_short_name,
                session_title,
                reason: reason.clone(),
                repo_dir: repo_dir.display().to_string(),
                repo_scope: requested_source.repo_scope.clone(),
                worktree_scope: requested_source.worktree_scope.clone(),
                release_notes: release_notes.clone(),
                command: command.display.clone(),
                requested_at: Utc::now().to_rfc3339(),
                started_at: None,
                completed_at: None,
                state: BuildRequestState::Attached,
                version: Some(requested_source.version_label.clone()),
                dedupe_key: Some(dedupe_key.clone()),
                requested_source: Some(requested_source.clone()),
                built_source: None,
                published_version: None,
                previous_current_version: None,
                last_progress: Some("attached to existing build".to_string()),
                validated: false,
                error: None,
                output_file: None,
                status_file: None,
                attached_to_request_id: Some(existing.request_id.clone()),
            };
            request.save()?;

            let request_id_for_task = request_id.clone();
            let existing_request_id = existing.request_id.clone();
            let info = background::global()
                .spawn_with_notify(
                    "selfdev-build-watch",
                    Some("build watch".to_string()),
                    &ctx.session_id,
                    notify,
                    wake,
                    move |output_path| async move {
                        SelfDevTool::follow_existing_build(
                            request_id_for_task,
                            existing_request_id,
                            output_path,
                        )
                        .await
                    },
                )
                .await;

            request.background_task_id = Some(info.task_id.clone());
            request.output_file = Some(info.output_file.display().to_string());
            request.status_file = Some(info.status_file.display().to_string());
            request.save()?;

            let delivery = if wake {
                "The requesting agent will be woken when the existing build finishes."
            } else if notify {
                "You will be notified when the existing build finishes."
            } else {
                "Completion delivery is disabled for this watcher."
            };
            let output = format!(
                "Matching self-dev build already queued/running, so this request was attached instead of spawning a duplicate build.\n\n- Your request ID: `{}`\n- Watcher task ID: `{}`\n- Existing request: `{}`\n- Requested by: {}\n- Reason: {}\n- Target version: `{}`\n- Source fingerprint: `{}`\n\n{}\n\n{}",
                request_id,
                info.task_id,
                existing.request_id,
                existing.display_owner(),
                existing.reason,
                requested_source.version_label,
                requested_source.fingerprint,
                delivery,
                crate::tool::BACKGROUND_WAIT_GUIDANCE
            );

            return Ok(ToolOutput::new(output).with_metadata(json!({
                "background": true,
                "deduped": true,
                "request_id": request_id,
                "task_id": info.task_id,
                "output_file": info.output_file.to_string_lossy(),
                "status_file": info.status_file.to_string_lossy(),
                "duplicate_of": {
                    "request_id": existing.request_id,
                    "task_id": existing.background_task_id,
                    "session_id": existing.session_id,
                    "session_short_name": existing.session_short_name,
                    "session_title": existing.session_title,
                    "reason": existing.reason,
                    "version": existing.version,
                    "source_fingerprint": existing
                        .requested_source
                        .as_ref()
                        .map(|source| source.fingerprint.clone()),
                }
            })));
        }

        let mut request = BuildRequest {
            request_id: request_id.clone(),
            background_task_id: None,
            session_id: ctx.session_id.clone(),
            session_short_name,
            session_title,
            reason: reason.clone(),
            repo_dir: repo_dir.display().to_string(),
            repo_scope: requested_source.repo_scope.clone(),
            worktree_scope: requested_source.worktree_scope.clone(),
            release_notes,
            command: command.display.clone(),
            requested_at: Utc::now().to_rfc3339(),
            started_at: None,
            completed_at: None,
            state: BuildRequestState::Queued,
            version: Some(requested_source.version_label.clone()),
            dedupe_key: Some(dedupe_key),
            requested_source: Some(requested_source.clone()),
            built_source: None,
            published_version: None,
            previous_current_version: None,
            last_progress: Some("queued".to_string()),
            validated: false,
            error: None,
            output_file: None,
            status_file: None,
            attached_to_request_id: None,
        };
        request.save()?;

        let queue_position =
            SelfDevTool::current_queue_position(&request_id, &requested_source.worktree_scope)?
                .unwrap_or(1);

        let request_id_for_task = request_id.clone();
        let repo_dir_for_task = repo_dir.clone();
        let command_for_task = command.clone();
        let reason_for_task = reason.clone();
        let info = background::global()
            .spawn_with_notify(
                "selfdev-build",
                Some("selfdev build".to_string()),
                &ctx.session_id,
                notify,
                wake,
                move |output_path| async move {
                    SelfDevTool::run_build_request(
                        request_id_for_task,
                        repo_dir_for_task,
                        command_for_task,
                        reason_for_task,
                        output_path,
                    )
                    .await
                },
            )
            .await;

        request.background_task_id = Some(info.task_id.clone());
        request.output_file = Some(info.output_file.display().to_string());
        request.status_file = Some(info.status_file.display().to_string());
        request.save()?;
        let delivery = if wake {
            "The requesting agent will be woken when the build completes."
        } else if notify {
            "You will be notified when the build completes."
        } else {
            "Completion delivery is disabled for this build request."
        };
        let mut output = format!(
            "Self-dev build queued in background.\n\n- Request ID: `{}`\n- Task ID: `{}`\n- Reason: {}\n- Target version: `{}`\n- Source fingerprint: `{}`\n- Command: `{}`\n- Queue position: {}\n- Output file: `{}`\n- Status file: `{}`\n\n{}",
            request_id,
            info.task_id,
            reason,
            requested_source.version_label,
            requested_source.fingerprint,
            command.display,
            queue_position,
            info.output_file.display(),
            info.status_file.display(),
            delivery
        );
        output.push_str("\n\n");
        output.push_str(crate::tool::BACKGROUND_WAIT_GUIDANCE);

        if let Some(ref blocker) = blocker {
            output.push_str(&format!(
                "\n\nCurrently blocked by: {}\nReason: {}",
                blocker.display_owner(),
                blocker.reason
            ));
        }

        output.push_str("\n\nAfter it finishes, use `selfdev reload` when you want to restart onto the new binary.");

        Ok(ToolOutput::new(output).with_metadata(json!({
            "background": true,
            "request_id": request_id,
            "task_id": info.task_id,
            "output_file": info.output_file.to_string_lossy(),
            "status_file": info.status_file.to_string_lossy(),
            "queue_position": queue_position,
            "version": requested_source.version_label,
            "source_fingerprint": requested_source.fingerprint,
            "blocked_by": blocker.as_ref().map(|request| json!({
                "session_id": request.session_id,
                "session_short_name": request.session_short_name,
                "session_title": request.session_title,
                "reason": request.reason,
                "version": request.version,
                "source_fingerprint": request
                    .requested_source
                    .as_ref()
                    .map(|source| source.fingerprint.clone()),
            }))
        })))
    }

    pub(super) async fn do_cancel_build(
        &self,
        request_id: Option<String>,
        task_id: Option<String>,
        ctx: &ToolContext,
    ) -> Result<ToolOutput> {
        let Some(mut request) =
            BuildRequest::find_by_request_or_task(request_id.as_deref(), task_id.as_deref())?
        else {
            return Ok(ToolOutput::new(
                "No self-dev build request matched the provided request_id/task_id.",
            ));
        };

        if request.session_id != ctx.session_id {
            return Ok(ToolOutput::new(format!(
                "That self-dev build request belongs to {}, not this session ({}).",
                request.display_owner(),
                ctx.session_id
            )));
        }

        if matches!(
            request.state,
            BuildRequestState::Completed | BuildRequestState::Failed | BuildRequestState::Cancelled
        ) {
            return Ok(ToolOutput::new(format!(
                "Build request `{}` is already in terminal state `{}`.",
                request.request_id,
                match request.state {
                    BuildRequestState::Completed => "completed",
                    BuildRequestState::Failed => "failed",
                    BuildRequestState::Cancelled => "cancelled",
                    _ => unreachable!(),
                }
            )));
        }

        let cancelled_task = if let Some(task_id) = request.background_task_id.as_deref() {
            background::global().cancel(task_id).await?
        } else {
            false
        };

        request.state = BuildRequestState::Cancelled;
        request.completed_at = Some(Utc::now().to_rfc3339());
        request.error = Some("Cancelled by user".to_string());
        request.save()?;

        Ok(ToolOutput::new(format!(
            "Cancelled self-dev build request `{}`.\n\n- Task cancelled: {}\n- Reason: {}\n- Target version: {}",
            request.request_id,
            if cancelled_task { "yes" } else { "no (task may have already finished)" },
            request.reason,
            request.version.as_deref().unwrap_or("unknown")
        ))
        .with_metadata(json!({
            "request_id": request.request_id,
            "task_id": request.background_task_id,
            "cancelled": true,
            "cancelled_task": cancelled_task,
        })))
    }
}
