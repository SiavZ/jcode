// Purpose: Queue a build, wait inline for it, and reload onto the published binary only when the persisted request completed.
// Invariants: Reload is skipped with the output tail when the build fails or is still running, and never starts without a publication record.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

impl SelfDevTool {
    fn read_output_tail(path: Option<&str>, max_lines: usize) -> Option<String> {
        let path = path?;
        let text = std::fs::read_to_string(path).ok()?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            return None;
        }
        let start = lines.len().saturating_sub(max_lines);
        Some(lines[start..].join("\n"))
    }

    /// Queue a build and, once it finishes successfully, reload onto the new
    /// binary in a single step. This is a convenience wrapper that chains
    /// `do_build` -> wait-for-completion -> `do_reload` so the agent does not
    /// have to manually poll the build and then issue a separate reload.
    pub(super) async fn do_build_reload(
        &self,
        reason: Option<String>,
        release_notes: Option<String>,
        target: Option<String>,
        context: Option<String>,
        ctx: &ToolContext,
    ) -> Result<ToolOutput> {
        // Queue the build. Disable per-task notify/wake delivery: this action
        // waits inline for completion, so a separate completion notification
        // would be redundant noise.
        let build_reason = reason
            .or_else(|| context.clone())
            .or_else(|| Some("selfdev build-reload".to_string()));
        let build_output = self
            .do_build(
                build_reason,
                release_notes,
                target,
                Some(false),
                Some(false),
                ctx,
            )
            .await?;

        let metadata = build_output.metadata.clone().unwrap_or_else(|| json!({}));
        let task_id = metadata
            .get("task_id")
            .and_then(|value| value.as_str())
            .map(|value| value.to_string());
        let request_id = metadata
            .get("request_id")
            .and_then(|value| value.as_str())
            .map(|value| value.to_string());

        let Some(task_id) = task_id else {
            // Should not happen for a freshly queued build, but degrade
            // gracefully: surface the build output and let the agent reload.
            return Ok(ToolOutput::new(format!(
                "{}\n\nCould not determine the build task id, so the automatic reload was skipped. Reload manually with `selfdev reload` once the build finishes.",
                build_output.output
            )));
        };

        // Wait inline for the build (and anything queued ahead of it) to finish.
        let wait = std::time::Duration::from_secs(SelfDevTool::build_reload_wait_secs());
        let wait_result = background::global().wait(&task_id, wait, false).await;

        let finished = matches!(
            wait_result
                .as_ref()
                .map(|result| result.task.status.clone()),
            Some(BackgroundTaskStatus::Completed)
                | Some(BackgroundTaskStatus::Superseded)
                | Some(BackgroundTaskStatus::Failed)
        );

        if !finished {
            return Ok(ToolOutput::new(format!(
                "{}\n\nThe build is still running after waiting {}s, so the automatic reload was not started yet. After it finishes, use `selfdev reload`.",
                build_output.output,
                wait.as_secs()
            ))
            .with_metadata(json!({
                "phase": "build",
                "build_finished": false,
                "request_id": request_id,
                "task_id": task_id,
            })));
        }

        // Resolve the final build outcome from the persisted request when
        // available (it carries published version / validation), falling back
        // to the background task status otherwise.
        let build_request = request_id
            .as_deref()
            .and_then(|id| match BuildRequest::load(id) {
                Ok(request) => request,
                Err(error) => {
                    crate::logging::warn(&format!(
                        "Could not load selfdev build request {id}: {error}"
                    ));
                    None
                }
            });
        let task_status = wait_result
            .as_ref()
            .map(|result| result.task.status.clone());

        let build_succeeded = match build_request.as_ref().map(|request| &request.state) {
            Some(BuildRequestState::Completed) => true,
            Some(_) => false,
            None => matches!(task_status, Some(BackgroundTaskStatus::Completed)),
        };

        if !build_succeeded {
            let detail = build_request
                .as_ref()
                .and_then(|request| request.error.clone())
                .or_else(|| {
                    wait_result
                        .as_ref()
                        .and_then(|result| result.task.error.clone())
                })
                .unwrap_or_else(|| "see build output for details".to_string());
            let state_label = build_request
                .as_ref()
                .map(|request| match request.state {
                    BuildRequestState::Superseded => "superseded",
                    BuildRequestState::Failed => "failed",
                    BuildRequestState::Cancelled => "cancelled",
                    BuildRequestState::Queued => "queued",
                    BuildRequestState::Building => "building",
                    BuildRequestState::Attached => "attached",
                    BuildRequestState::Completed => "completed",
                })
                .unwrap_or("unknown");
            let output_tail = Self::read_output_tail(
                build_request
                    .as_ref()
                    .and_then(|request| request.output_file.as_deref())
                    .or_else(|| metadata.get("output_file").and_then(|value| value.as_str())),
                25,
            );
            let mut message = format!(
                "Build did not complete successfully (state: {state_label}), so the automatic reload was skipped.\n\nReason: {detail}"
            );
            if let Some(tail) = output_tail {
                message.push_str(&format!("\n\nLast build output:\n```text\n{tail}\n```"));
            }
            return Ok(ToolOutput::new(message).with_metadata(json!({
                "phase": "build",
                "build_finished": true,
                "build_succeeded": false,
                "state": state_label,
                "request_id": request_id,
                "task_id": task_id,
            })));
        }

        let request = build_request.as_ref().ok_or_else(|| {
            anyhow::anyhow!("Build completed without a publication record. Reload skipped.")
        })?;
        let reload_output = self
            .do_reload(
                context,
                &ctx.session_id,
                ctx.execution_mode,
                ctx.working_dir.as_deref(),
                Some(request),
            )
            .await?;

        let published_version = request.published_version.clone();
        let mut combined = String::from("Build completed successfully");
        if let Some(version) = published_version.as_deref() {
            combined.push_str(&format!(" (version `{version}`)"));
        }
        combined.push_str(", now reloading.\n\n");
        if (request.validated || request.attached_to_request_id.is_some())
            && let Some(progress) = request.last_progress.as_deref()
        {
            combined.push_str(progress);
            combined.push_str("\n\n");
        }
        combined.push_str(&reload_output.output);

        let mut reload_metadata = reload_output.metadata.unwrap_or_else(|| json!({}));
        if let Some(map) = reload_metadata.as_object_mut() {
            map.insert("phase".to_string(), json!("reload"));
            map.insert("build_finished".to_string(), json!(true));
            map.insert("build_succeeded".to_string(), json!(true));
            if let Some(request_id) = request_id.as_deref() {
                map.insert("request_id".to_string(), json!(request_id));
            }
            map.insert("task_id".to_string(), json!(task_id));
            if let Some(version) = published_version {
                map.insert("published_version".to_string(), json!(version));
            }
        }

        Ok(ToolOutput::new(combined).with_metadata(reload_metadata))
    }
}
