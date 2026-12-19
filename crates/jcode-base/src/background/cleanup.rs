// Purpose: Remove stale task artifacts subject to age, session and status filters.
// Invariants: Keep live handoff sources and recent replacement files, and count only successful removals.
// Outbound module/file tree:
// crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background.rs
// └── crates/jcode-base/src/background/live_output_tests.rs
use super::*;

impl BackgroundTaskManager {
    /// Clean up old task files (older than specified hours).
    pub async fn cleanup(&self, max_age_hours: u64) -> Result<usize> {
        Ok(self
            .cleanup_filtered(max_age_hours, &std::collections::HashSet::new(), false)
            .await?
            .removed_files)
    }

    /// Clean up old task files, skipping running tasks and optionally filtering by status.
    pub async fn cleanup_filtered(
        &self,
        max_age_hours: u64,
        status_filter: &std::collections::HashSet<&str>,
        dry_run: bool,
    ) -> Result<BackgroundCleanupResult> {
        let mut result = BackgroundCleanupResult {
            matched_files: 0,
            removed_files: 0,
            skipped_running_files: 0,
        };
        let now = std::time::SystemTime::now();
        let cutoff = now - std::time::Duration::from_secs(max_age_hours * 3600);
        // A `replace_file` temp this young may be mid-write; older is an orphan.
        let temp_cutoff = now - std::time::Duration::from_secs(3600);
        // A running handed-off shell still reads its own output to build its result.
        let live_sources: std::collections::HashSet<_> = self
            .tasks
            .read()
            .await
            .values()
            .filter_map(|task| task.handoff.as_ref())
            .flat_map(|handoff| handoff.output_sources())
            .collect();

        if let Ok(mut entries) = fs::read_dir(&self.output_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                let Ok(metadata) = fs::metadata(&path).await else {
                    continue;
                };
                let Ok(modified) = metadata.modified() else {
                    continue;
                };
                if modified >= cutoff
                    || path.extension().and_then(|ext| ext.to_str()) == Some("tmp")
                        && modified >= temp_cutoff
                {
                    continue;
                }

                if live_sources.contains(&path) {
                    result.skipped_running_files += 1;
                    continue;
                }

                let mut associated_status = None;
                if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                    associated_status = self.read_status_file(&path).await;
                } else if path.extension().and_then(|ext| ext.to_str()) == Some("output")
                    && let Some(task_id) = path.file_stem().and_then(|stem| stem.to_str())
                {
                    associated_status = self.status(task_id).await;
                }

                if let Some(status) = associated_status.as_ref() {
                    if status.status == BackgroundTaskStatus::Running {
                        result.skipped_running_files += 1;
                        continue;
                    }
                    let status_label = match status.status {
                        BackgroundTaskStatus::Running => "running",
                        BackgroundTaskStatus::Completed => "completed",
                        BackgroundTaskStatus::Superseded => "superseded",
                        BackgroundTaskStatus::Failed => "failed",
                    };
                    if !status_filter.is_empty() && !status_filter.contains(status_label) {
                        continue;
                    }
                } else if !status_filter.is_empty() {
                    continue;
                }

                result.matched_files += 1;
                if !dry_run {
                    match fs::remove_file(&path).await {
                        Ok(()) => result.removed_files += 1,
                        // Another cleanup (the daemon or a client) removed it first.
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
            }
        }

        if dry_run {
            result.removed_files = result.matched_files;
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cleanup_reports_removal_failure_instead_of_counting_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manager = BackgroundTaskManager::with_output_dir(dir.path().to_path_buf());
        let unremovable = dir.path().join("nested.output");
        std::fs::create_dir(&unremovable)?;
        assert!(manager.cleanup(0).await.is_err());
        assert!(unremovable.is_dir());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_cleanups_each_succeed_and_remove_every_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let files = 400;
        for index in 0..files {
            std::fs::write(dir.path().join(format!("{index}.output")), "done")?;
        }
        let first = BackgroundTaskManager::with_output_dir(dir.path().to_path_buf());
        let second = BackgroundTaskManager::with_output_dir(dir.path().to_path_buf());
        let (first, second) = tokio::join!(
            tokio::spawn(async move { first.cleanup(0).await }),
            tokio::spawn(async move { second.cleanup(0).await }),
        );
        // At least once each: APFS can report success to both racing unlinks.
        assert!(first?? + second?? >= files);
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn cleanup_keeps_a_status_replacement_that_may_be_mid_write() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manager = BackgroundTaskManager::with_output_dir(dir.path().to_path_buf());
        let in_flight = dir.path().join("task.status.json.1.0.tmp");
        std::fs::write(&in_flight, "{")?;
        let finished = dir.path().join("old.output");
        std::fs::write(&finished, "done")?;
        assert_eq!(manager.cleanup(0).await?, 1);
        assert!(in_flight.exists());
        assert!(!finished.exists());
        Ok(())
    }
}
