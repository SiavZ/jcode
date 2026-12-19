// Purpose: Stream command output lines into task files and route parsed progress to the background manager, including before and after timeout promotion.
// Invariants: Reported progress markers stay out of task output, the latest pre-promotion update is flushed when a task attaches, and the detached follower drains once after the task stops running.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/progress.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

fn task_id_from_output_path(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

pub(super) async fn handle_background_output_line(
    output_path: &Path,
    file: &mut tokio::fs::File,
    raw_line: &str,
    stderr: bool,
) {
    match parse_progress_line(raw_line) {
        Ok(Some(update)) => {
            let (ProgressLineUpdate::Progress(progress) | ProgressLineUpdate::Checkpoint(progress)) =
                &update;
            let reported = progress.source == BackgroundTaskProgressSource::Reported;
            if let Some(task_id) = task_id_from_output_path(output_path) {
                apply_progress_update(task_id, update).await;
            }
            if reported {
                return;
            }
        }
        Ok(None) => {}
        Err(err) => {
            let warning = format!("[jcode warning] failed to parse background progress: {err}\n");
            file.write_all(warning.as_bytes()).await.ok();
            file.flush().await.ok();
        }
    }

    let rendered = if stderr {
        format!("[stderr] {}\n", raw_line)
    } else {
        format!("{}\n", raw_line)
    };
    file.write_all(rendered.as_bytes()).await.ok();
    file.flush().await.ok();
}

async fn apply_progress_update(task_id: &str, update: ProgressLineUpdate) {
    let manager = crate::background::global();
    let _ = match update {
        ProgressLineUpdate::Progress(progress) => manager.update_progress(task_id, progress).await,
        ProgressLineUpdate::Checkpoint(progress) => {
            manager.update_checkpoint(task_id, progress).await
        }
    };
}

/// Progress state for a foreground command that may be promoted to a
/// background task if it exceeds the foreground timeout.
///
/// Before promotion there is no task to attach progress to, so only the most
/// recent update is kept. When the command is promoted, `attach_task` flushes
/// that pending update so the task row starts at the real percentage instead
/// of 0%, and later updates stream directly to the background manager.
#[derive(Default)]
pub(super) struct PromotedCommandProgress {
    task_id: std::sync::OnceLock<String>,
    pending: std::sync::Mutex<Option<ProgressLineUpdate>>,
}

impl PromotedCommandProgress {
    async fn record(&self, update: ProgressLineUpdate) {
        let direct = {
            let mut pending = self.pending.lock().expect("progress mutex poisoned");
            if self.task_id.get().is_none() {
                *pending = Some(update);
                None
            } else {
                Some(update)
            }
        };
        if let Some(update) = direct
            && let Some(task_id) = self.task_id.get()
        {
            apply_progress_update(task_id, update).await;
        }
    }

    pub(super) async fn attach_task(&self, task_id: &str) {
        let _ = self.task_id.set(task_id.to_string());
        let pending = self.pending.lock().expect("progress mutex poisoned").take();
        if let Some(update) = pending {
            apply_progress_update(task_id, update).await;
        }
    }
}

/// Collect a command's output stream line by line, reporting any parsed
/// progress so a later background promotion has live progress instead of
/// sitting at 0% until completion.
pub(super) async fn collect_output_reporting_progress<R>(
    reader: Option<R>,
    progress: std::sync::Arc<PromotedCommandProgress>,
) -> String
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buf = String::new();
    let Some(reader) = reader else {
        return buf;
    };
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(Some(update)) = parse_progress_line(&line) {
            progress.record(update).await;
        }
        buf.push_str(&line);
        buf.push('\n');
    }
    buf
}

/// Tail a detached background task's output file and translate progress lines
/// into background-manager progress updates.
///
/// Detached commands write directly to their output file, so nothing in-process
/// sees their output as it streams. This follower polls the file while the task
/// is `Running`, parsing complete lines from where it left off. It performs one
/// final drain after the task leaves `Running` and then exits.
#[cfg(unix)]
pub(super) fn spawn_detached_progress_follower(task_id: String, output_file: std::path::PathBuf) {
    tokio::spawn(async move {
        let manager = crate::background::global();
        let mut pos: u64 = 0;
        let mut partial: Vec<u8> = Vec::new();
        loop {
            let running = manager
                .status(&task_id)
                .await
                .map(|status| status.status == crate::bus::BackgroundTaskStatus::Running)
                .unwrap_or(false);

            if let Ok(mut file) = tokio::fs::File::open(&output_file).await {
                use tokio::io::AsyncSeekExt;
                if file.seek(std::io::SeekFrom::Start(pos)).await.is_ok() {
                    let mut chunk = Vec::new();
                    if file.read_to_end(&mut chunk).await.is_ok() && !chunk.is_empty() {
                        pos += chunk.len() as u64;
                        partial.extend_from_slice(&chunk);
                        while let Some(newline) = partial.iter().position(|byte| *byte == b'\n') {
                            let line: Vec<u8> = partial.drain(..=newline).collect();
                            let line = String::from_utf8_lossy(&line);
                            if let Ok(Some(update)) = parse_progress_line(line.trim_end()) {
                                apply_progress_update(&task_id, update).await;
                            }
                        }
                    }
                }
            }

            if !running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
}
