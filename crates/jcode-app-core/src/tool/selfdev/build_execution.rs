// Purpose: Wait for a queued self-dev build turn, stream the build command to its output file, then validate, gate and publish the result.
// Invariants: A build runs only at the head of its worktree queue under the build lock, the auth regression gate runs before publication, and source changes after the build mark it superseded rather than failed.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: tokio [runtime]
use super::*;

impl SelfDevTool {
    async fn append_output_line(file: &mut tokio::fs::File, line: impl AsRef<str>) {
        let _ = file.write_all(line.as_ref().as_bytes()).await;
        let _ = file.write_all(b"\n").await;
        let _ = file.flush().await;
    }

    async fn wait_for_turn(
        request_id: &str,
        worktree_scope: &str,
        file: &mut tokio::fs::File,
    ) -> Result<BuildLockGuard> {
        let mut last_note: Option<String> = None;
        // Tolerate transient lookup misses: a concurrent save() of this (or
        // any) request file can momentarily make it unreadable, and load_all
        // silently skips unreadable entries. Only a *persistent* absence means
        // the request was actually pruned/cancelled.
        let mut missing_streak = 0u32;
        loop {
            let pending = BuildRequest::pending_requests_for_scope(worktree_scope)?;
            let my_index = match pending
                .iter()
                .position(|request| request.request_id == request_id)
            {
                Some(idx) => {
                    missing_streak = 0;
                    idx
                }
                None => {
                    missing_streak += 1;
                    if missing_streak >= 4 {
                        anyhow::bail!("Queued build request {} disappeared", request_id);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    continue;
                }
            };

            if my_index == 0
                && let Some(lock) = Self::try_acquire_build_lock(worktree_scope)?
            {
                return Ok(lock);
            }

            let note = if my_index == 0 {
                Some("Waiting for the self-dev build lock to become available".to_string())
            } else {
                pending.get(my_index - 1).map(|request| {
                    format!(
                        "Waiting in queue behind {} — {}",
                        request.display_owner(),
                        request.reason
                    )
                })
            };
            if note.as_ref() != last_note.as_ref() {
                if let Some(note) = note.as_ref() {
                    Self::append_output_line(file, note).await;
                }
                last_note = note;
            }

            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    async fn stream_build_command(
        repo_dir: PathBuf,
        command: SelfDevBuildCommand,
        output_path: PathBuf,
    ) -> Result<TaskResult> {
        let mut cmd = jcode_env::tokio_command(&command.program);
        cmd.args(&command.args)
            .current_dir(&repo_dir)
            .env(
                "JCODE_DEV_CARGO_SCRIPT",
                repo_dir.join("scripts").join("dev_cargo.sh"),
            )
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| anyhow::anyhow!("Failed to spawn build command: {}", e))?;

        let mut file = tokio::fs::File::create(&output_path)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create output file: {}", e))?;
        Self::append_output_line(
            &mut file,
            format!("Starting build with {}", command.display),
        )
        .await;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let mut stdout_lines = stdout.map(|s| BufReader::new(s).lines());
        let mut stderr_lines = stderr.map(|s| BufReader::new(s).lines());
        let mut stdout_done = stdout_lines.is_none();
        let mut stderr_done = stderr_lines.is_none();

        while !stdout_done || !stderr_done {
            tokio::select! {
                line = async {
                    match stdout_lines.as_mut() {
                        Some(r) => r.next_line().await,
                        None => std::future::pending().await,
                    }
                }, if !stdout_done => {
                    match line {
                        Ok(Some(line)) => Self::append_output_line(&mut file, line).await,
                        _ => stdout_done = true,
                    }
                }
                line = async {
                    match stderr_lines.as_mut() {
                        Some(r) => r.next_line().await,
                        None => std::future::pending().await,
                    }
                }, if !stderr_done => {
                    match line {
                        Ok(Some(line)) => Self::append_output_line(&mut file, format!("[stderr] {}", line)).await,
                        _ => stderr_done = true,
                    }
                }
            }
        }

        let status = child.wait().await?;
        let exit_code = status.code();
        Self::append_output_line(
            &mut file,
            format!(
                "--- Command finished with exit code: {} ---",
                exit_code.unwrap_or(-1)
            ),
        )
        .await;

        if status.success() {
            Ok(TaskResult::completed(exit_code))
        } else {
            Ok(TaskResult::failed(
                exit_code,
                format!("Command exited with code {}", exit_code.unwrap_or(-1)),
            ))
        }
    }

    async fn run_test_build(output_path: PathBuf, reason: &str) -> Result<TaskResult> {
        let mut file = tokio::fs::File::create(&output_path)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create output file: {}", e))?;
        Self::append_output_line(
            &mut file,
            format!("[test mode] Simulated selfdev build for reason: {}", reason),
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        Self::append_output_line(&mut file, "--- Command finished with exit code: 0 ---").await;
        Ok(TaskResult::completed(Some(0)))
    }

    pub(super) async fn follow_existing_build(
        request_id: String,
        original_request_id: String,
        output_path: PathBuf,
    ) -> Result<TaskResult> {
        let mut file = tokio::fs::File::create(&output_path)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create output file: {}", e))?;
        Self::append_output_line(
            &mut file,
            format!(
                "Attached to existing selfdev build request {} instead of spawning a duplicate build.",
                original_request_id
            ),
        )
        .await;

        loop {
            let Some(original) = BuildRequest::load(&original_request_id)? else {
                anyhow::bail!("Original build request {} disappeared", original_request_id);
            };
            match original.state {
                BuildRequestState::Queued | BuildRequestState::Building => {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                BuildRequestState::Completed => {
                    let mut request = BuildRequest::load(&request_id)?.ok_or_else(|| {
                        anyhow::anyhow!("Attached build request {} disappeared", request_id)
                    })?;
                    request.state = BuildRequestState::Completed;
                    request.built_source = original.built_source;
                    request.published_version = original.published_version;
                    request.previous_current_version = original.previous_current_version;
                    request.validated = original.validated;
                    request.completed_at = Some(Utc::now().to_rfc3339());
                    request.error = None;
                    request.last_progress = original.last_progress.filter(|_| original.validated);
                    if let Some(progress) = &request.last_progress {
                        Self::append_output_line(&mut file, progress).await;
                    }
                    request.save()?;
                    Self::append_output_line(
                        &mut file,
                        format!(
                            "Original build {} completed successfully.",
                            original_request_id
                        ),
                    )
                    .await;
                    return Ok(TaskResult::completed(Some(0)));
                }
                BuildRequestState::Superseded => {
                    let mut request = BuildRequest::load(&request_id)?.ok_or_else(|| {
                        anyhow::anyhow!("Attached build request {} disappeared", request_id)
                    })?;
                    request.state = BuildRequestState::Superseded;
                    request.completed_at = Some(Utc::now().to_rfc3339());
                    request.error = original.error.clone();
                    request.save()?;
                    let detail = original.error.clone().unwrap_or_else(|| {
                        format!(
                            "Original build {} completed but was superseded before activation",
                            original_request_id
                        )
                    });
                    Self::append_output_line(&mut file, &detail).await;
                    return Ok(TaskResult::superseded(Some(0), detail));
                }
                BuildRequestState::Failed | BuildRequestState::Cancelled => {
                    let mut request = BuildRequest::load(&request_id)?.ok_or_else(|| {
                        anyhow::anyhow!("Attached build request {} disappeared", request_id)
                    })?;
                    request.state = original.state.clone();
                    request.completed_at = Some(Utc::now().to_rfc3339());
                    request.error = original.error.clone();
                    request.save()?;
                    let error = original.error.clone().unwrap_or_else(|| {
                        format!("Original build {} did not complete", original_request_id)
                    });
                    Self::append_output_line(&mut file, &error).await;
                    return Ok(TaskResult::failed(None, error));
                }
                BuildRequestState::Attached => {
                    anyhow::bail!(
                        "Original build request {} is attached, not build-producing",
                        original_request_id
                    );
                }
            }
        }
    }

    pub(super) async fn run_build_request(
        request_id: String,
        repo_dir: PathBuf,
        command: SelfDevBuildCommand,
        reason: String,
        output_path: PathBuf,
    ) -> Result<TaskResult> {
        let mut request = BuildRequest::load(&request_id)?
            .ok_or_else(|| anyhow::anyhow!("Missing queued build request {}", request_id))?;
        let mut queue_file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&output_path)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to open output file: {}", e))?;

        let worktree_scope = request.worktree_scope.clone();
        let _lock = Self::wait_for_turn(&request_id, &worktree_scope, &mut queue_file).await?;
        let expected_source = request
            .requested_source
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Missing requested source state for {}", request_id))?;
        let actual_source = if Self::is_test_session() {
            expected_source.clone()
        } else {
            build::ensure_source_state_matches(&repo_dir, &expected_source)?
        };
        request.state = BuildRequestState::Building;
        request.started_at = Some(Utc::now().to_rfc3339());
        request.version = Some(expected_source.version_label.clone());
        request.built_source = Some(actual_source.clone());
        request.last_progress = Some("building".to_string());
        request.save()?;
        Self::append_output_line(&mut queue_file, format!("Build starting now: {}", reason)).await;
        drop(queue_file);

        let result = if Self::is_test_session() {
            Self::run_test_build(output_path.clone(), &reason).await?
        } else {
            let release =
                build::selfdev_release_candidate(&repo_dir, &actual_source, &request.session_id);
            let result =
                Self::stream_build_command(repo_dir.clone(), command.clone(), output_path.clone())
                    .await?;
            if result.error.is_none() {
                match build::ensure_source_state_matches(&repo_dir, &expected_source) {
                    Ok(source_after_build) => {
                        build::write_current_dev_binary_source_metadata(
                            &repo_dir,
                            &source_after_build,
                        )?;
                        let (gate_repo, gate_source) =
                            (repo_dir.clone(), source_after_build.clone());
                        tokio::task::spawn_blocking(move || {
                            build::run_auth_regression_gate_for_source(&gate_repo, &gate_source)
                        })
                        .await??;
                        let published = build::publish_local_current_build_for_source(
                            &repo_dir,
                            &source_after_build,
                        )?;
                        let mut manifest = build::BuildManifest::load()?;
                        let mut info = build::current_build_info(&repo_dir)?;
                        info.version_label = Some(published.version.clone());
                        manifest.add_to_history(info)?;
                        let mut request = BuildRequest::load(&request_id)?.ok_or_else(|| {
                            anyhow::anyhow!("Missing queued build request {}", request_id)
                        })?;
                        request.published_version = Some(published.version);
                        request.previous_current_version = published.previous_current_version;
                        request.validated = true;
                        let receipt = release
                            .filter(|_| {
                                result.status == Some(BackgroundTaskStatus::Completed)
                                    && request.state != BuildRequestState::Cancelled
                            })
                            .map(|release| {
                                release.dispatch_success(
                                    &request_id,
                                    request.public_build_notes().as_deref(),
                                )
                            });
                        request.last_progress = Some(
                            receipt
                                .clone()
                                .unwrap_or_else(|| "published and smoke-tested".to_string()),
                        );
                        request.save()?;
                        if let Some(receipt) = receipt
                            && let Ok(mut file) = tokio::fs::OpenOptions::new()
                                .append(true)
                                .open(&output_path)
                                .await
                        {
                            Self::append_output_line(&mut file, receipt).await;
                        }
                        result
                    }
                    Err(err) => {
                        let detail = format!(
                            "Build completed successfully, but the source changed before activation. Marking this result as superseded instead of failed. {}",
                            err
                        );
                        let mut file = tokio::fs::OpenOptions::new()
                            .append(true)
                            .open(&output_path)
                            .await
                            .map_err(|e| anyhow::anyhow!("Failed to append output note: {}", e))?;
                        Self::append_output_line(&mut file, &detail).await;
                        TaskResult::superseded(result.exit_code.or(Some(0)), detail)
                    }
                }
            } else {
                result
            }
        };

        let mut request = BuildRequest::load(&request_id)?
            .ok_or_else(|| anyhow::anyhow!("Missing queued build request {}", request_id))?;
        request.completed_at = Some(Utc::now().to_rfc3339());
        request.state = match result
            .status
            .as_ref()
            .unwrap_or(&BackgroundTaskStatus::Failed)
        {
            BackgroundTaskStatus::Completed => BuildRequestState::Completed,
            BackgroundTaskStatus::Superseded => BuildRequestState::Superseded,
            BackgroundTaskStatus::Failed => BuildRequestState::Failed,
            BackgroundTaskStatus::Running => BuildRequestState::Building,
        };
        request.error = result.error.clone();
        request.last_progress = match request.state {
            BuildRequestState::Completed => request
                .last_progress
                .take()
                .or_else(|| Some("completed".to_string())),
            BuildRequestState::Superseded => Some("superseded by newer source state".to_string()),
            BuildRequestState::Failed => Some("failed".to_string()),
            BuildRequestState::Building => Some("building".to_string()),
            BuildRequestState::Queued => Some("queued".to_string()),
            BuildRequestState::Attached => Some("attached".to_string()),
            BuildRequestState::Cancelled => Some("cancelled".to_string()),
        };
        request.save()?;
        Ok(result)
    }
}
