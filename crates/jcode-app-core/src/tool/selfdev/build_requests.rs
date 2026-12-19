// Purpose: Persist, load, archive and reconcile self-dev build requests against their background task status files.
// Invariants: Terminal history beyond the limit moves to an archive directory, and pending requests within the 30 second bootstrap grace are never pruned as stale.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
use super::*;

impl BuildRequest {
    const DEFAULT_TERMINAL_HISTORY_LIMIT: usize = 256;

    pub(super) fn requests_dir() -> Result<PathBuf> {
        let dir = storage::jcode_dir()?.join("selfdev-build-requests");
        storage::ensure_dir(&dir)?;
        Ok(dir)
    }

    fn path_for_request(request_id: &str) -> Result<PathBuf> {
        Ok(Self::requests_dir()?.join(format!("{}.json", request_id)))
    }

    pub(super) fn save(&self) -> Result<()> {
        storage::write_json(&Self::path_for_request(&self.request_id)?, self)?;
        if self.is_terminal() {
            // Queue polling runs twice per second and historically reparsed every
            // request ever created. On a long-lived development machine that grew
            // past 4,000 JSON files, wasting ~40-150 ms per poll. Preserve older
            // diagnostics in an archive subdirectory while keeping the hot queue
            // directory bounded.
            let _ = Self::archive_old_terminal_requests();
        }
        Ok(())
    }

    fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            BuildRequestState::Completed
                | BuildRequestState::Superseded
                | BuildRequestState::Failed
                | BuildRequestState::Cancelled
        )
    }

    fn terminal_history_limit() -> usize {
        jcode_env::var("JCODE_SELFDEV_REQUEST_HISTORY_LIMIT")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|limit| *limit > 0)
            .unwrap_or(Self::DEFAULT_TERMINAL_HISTORY_LIMIT)
    }

    fn archive_old_terminal_requests() -> Result<usize> {
        let requests = Self::load_all()?;
        Self::archive_terminal_requests(&requests)
    }

    fn archive_terminal_requests(requests: &[Self]) -> Result<usize> {
        let limit = Self::terminal_history_limit();
        let mut terminal = requests
            .iter()
            .filter(|request| request.is_terminal())
            .cloned()
            .collect::<Vec<_>>();
        if terminal.len() <= limit {
            return Ok(0);
        }

        terminal.sort_by(|a, b| {
            b.requested_at
                .cmp(&a.requested_at)
                .then_with(|| b.request_id.cmp(&a.request_id))
        });
        let archive_dir = Self::requests_dir()?.join("archive");
        storage::ensure_dir(&archive_dir)?;
        let mut archived = 0;
        for request in terminal.into_iter().skip(limit) {
            let path = Self::path_for_request(&request.request_id)?;
            if let Some(file_name) = path.file_name()
                && path.exists()
                && std::fs::rename(&path, archive_dir.join(file_name)).is_ok()
            {
                archived += 1;
            }
            let backup = path.with_extension("bak");
            if let Some(file_name) = backup.file_name()
                && backup.exists()
            {
                let _ = std::fs::rename(&backup, archive_dir.join(file_name));
            }
        }
        Ok(archived)
    }

    pub(super) fn load(request_id: &str) -> Result<Option<Self>> {
        let path = Self::path_for_request(request_id)?;
        if path.exists() {
            Ok(Some(storage::read_json(&path)?))
        } else {
            Ok(None)
        }
    }

    pub(super) fn load_all() -> Result<Vec<Self>> {
        let dir = Self::requests_dir()?;
        let mut requests = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if let Ok(request) = storage::read_json::<Self>(&path) {
                requests.push(request);
            }
        }
        requests.sort_by(|a, b| {
            a.requested_at
                .cmp(&b.requested_at)
                .then_with(|| a.request_id.cmp(&b.request_id))
        });
        Ok(requests)
    }

    pub(super) fn pending_requests() -> Result<Vec<Self>> {
        // Compact legacy history before entering the 500 ms queue polling loop.
        // Reuse this poll's loaded requests so history maintenance does not double
        // the number of JSON files parsed on every pass.
        let requests = Self::load_all()?;
        let _ = Self::archive_terminal_requests(&requests);
        let mut pending = Vec::new();

        for mut request in requests {
            if !matches!(
                request.state,
                BuildRequestState::Queued | BuildRequestState::Building
            ) {
                continue;
            }

            if request.reconcile_pending_state()? {
                pending.push(request);
            }
        }

        Ok(pending)
    }

    pub(super) fn pending_requests_for_scope(worktree_scope: &str) -> Result<Vec<Self>> {
        Ok(Self::pending_requests()?
            .into_iter()
            .filter(|request| request.worktree_scope == worktree_scope)
            .collect())
    }

    pub(super) fn attached_watchers(parent_request_id: &str) -> Result<Vec<Self>> {
        Ok(Self::load_all()?
            .into_iter()
            .filter(|request| {
                request.attached_to_request_id.as_deref() == Some(parent_request_id)
                    && request.state == BuildRequestState::Attached
            })
            .collect())
    }

    pub(super) fn public_build_notes(&self) -> Option<String> {
        let mut highlights = Vec::new();
        for notes in self.release_notes.iter().cloned().chain(
            Self::attached_watchers(&self.request_id)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|w| w.release_notes),
        ) {
            if !highlights.contains(&notes) {
                highlights.push(notes);
            }
        }
        (!highlights.is_empty()).then(|| highlights.join("\n"))
    }

    pub(super) fn find_duplicate_pending(
        worktree_scope: &str,
        dedupe_key: &str,
    ) -> Result<Option<Self>> {
        Ok(Self::pending_requests_for_scope(worktree_scope)?
            .into_iter()
            .find(|request| request.dedupe_key.as_deref() == Some(dedupe_key)))
    }

    pub(super) fn find_by_request_or_task(
        request_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<Option<Self>> {
        if let Some(request_id) = request_id {
            return Self::load(request_id);
        }
        let Some(task_id) = task_id else {
            return Ok(None);
        };
        Ok(Self::load_all()?
            .into_iter()
            .find(|request| request.background_task_id.as_deref() == Some(task_id)))
    }

    pub(super) fn display_owner(&self) -> String {
        if let Some(short_name) = self.session_short_name.as_deref() {
            return format!("{} ({})", short_name, self.session_id);
        }
        if let Some(title) = self.session_title.as_deref() {
            return format!("{} ({})", title, self.session_id);
        }
        self.session_id.clone()
    }

    fn status_path(&self) -> Option<PathBuf> {
        self.status_file.as_ref().map(PathBuf::from).or_else(|| {
            self.background_task_id.as_ref().map(|task_id| {
                crate::todo::store::background_task_dir().join(format!("{}.status.json", task_id))
            })
        })
    }

    fn mark_stale(&mut self, detail: impl Into<String>) -> Result<()> {
        self.state = BuildRequestState::Failed;
        self.completed_at = Some(Utc::now().to_rfc3339());
        self.error = Some(detail.into());
        self.save()
    }

    /// Freshly enqueued requests are saved *before* their background task id
    /// and status file exist (the handler saves once, spawns the task, then
    /// saves again with the task metadata). The spawned task itself - or any
    /// concurrent `selfdev status` / queue poll - can reconcile in that window
    /// and must not prune the request as stale, or the build dies instantly
    /// with "Queued build request disappeared".
    fn within_bootstrap_grace(&self) -> bool {
        const BOOTSTRAP_GRACE_SECS: i64 = 30;
        chrono::DateTime::parse_from_rfc3339(&self.requested_at)
            .map(|requested| {
                Utc::now().signed_duration_since(requested.with_timezone(&Utc))
                    < chrono::Duration::seconds(BOOTSTRAP_GRACE_SECS)
            })
            .unwrap_or(false)
    }

    pub(super) fn reconcile_pending_state(&mut self) -> Result<bool> {
        let Some(task_id) = self.background_task_id.as_deref() else {
            if self.within_bootstrap_grace() {
                return Ok(true);
            }
            self.mark_stale("Self-dev build request is missing its background task id.")?;
            return Ok(false);
        };

        let Some(status_path) = self.status_path() else {
            if self.within_bootstrap_grace() {
                return Ok(true);
            }
            self.mark_stale("Self-dev build request is missing its task status path.")?;
            return Ok(false);
        };

        let Some(task_status) = (if status_path.exists() && status_path.is_file() {
            storage::read_json::<background::TaskStatusFile>(&status_path).ok()
        } else {
            None
        }) else {
            if self.within_bootstrap_grace() {
                return Ok(true);
            }
            self.mark_stale(
                "Background task status file is missing; pruning stale self-dev build request.",
            )?;
            return Ok(false);
        };

        match task_status.status {
            BackgroundTaskStatus::Running => {
                if task_status.detached || background::global().is_live_task(task_id) {
                    Ok(true)
                } else if self.within_bootstrap_grace() {
                    // The status file is written and the build future spawned
                    // *before* the task is registered in the in-process task
                    // map. The freshly spawned build task can reach this check
                    // (via wait_for_turn) ahead of that registration, and
                    // is_live_task also returns false while the map's write
                    // lock is held. Without this grace the request marks
                    // itself stale and the build fails with "queued build
                    // request disappeared".
                    Ok(true)
                } else {
                    self.mark_stale(
                        "Background task is no longer live; pruning stale self-dev build request.",
                    )?;
                    Ok(false)
                }
            }
            BackgroundTaskStatus::Completed => {
                self.state = BuildRequestState::Completed;
                self.completed_at = task_status
                    .completed_at
                    .clone()
                    .or_else(|| Some(Utc::now().to_rfc3339()));
                self.error = None;
                self.save()?;
                Ok(false)
            }
            BackgroundTaskStatus::Superseded => {
                self.state = BuildRequestState::Superseded;
                self.completed_at = task_status
                    .completed_at
                    .clone()
                    .or_else(|| Some(Utc::now().to_rfc3339()));
                self.error = task_status.error.clone();
                self.save()?;
                Ok(false)
            }
            BackgroundTaskStatus::Failed => {
                self.state = BuildRequestState::Failed;
                self.completed_at = task_status
                    .completed_at
                    .clone()
                    .or_else(|| Some(Utc::now().to_rfc3339()));
                self.error = task_status.error.clone().or_else(|| {
                    Some("Background task failed without an error message.".to_string())
                });
                self.save()?;
                Ok(false)
            }
        }
    }
}
