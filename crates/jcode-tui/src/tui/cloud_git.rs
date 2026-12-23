// Purpose: Collect independent local and remote Git snapshots through bounded child processes.
// Invariants: Keep I/O off the renderer, reject incomplete output and slow background polling until focus or explicit refresh.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_output.rs
// ├── crates/jcode-tui/src/tui/cloud_git/tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr.rs
// ├── crates/jcode-tui/src/tui/cloud_latency.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/focus_carryover.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── external: libc [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/cloud_git/tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/cloud_status/tests.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// └── crates/jcode-tui/src/tui/ui_tests/cloud_directories.rs
//! Independent, read-only git snapshots for a local TUI attached over SSH.
//! No render-time process or network I/O. Each source owns one bounded worker
//! and retries after failures. SSH does not require a matching remote Jcode.
use super::info_widget::{DirtyFile, GitInfo};
#[cfg(not(test))]
use std::path::PathBuf;
#[cfg(not(test))]
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncReadExt;
#[path = "cloud_git_stderr.rs"]
mod stderr_timing;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum RepoState {
    #[default]
    Loading,
    Unavailable,
    NoRepository,
    Ready(GitInfo),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DualGitInfo {
    pub local_is_source: bool,
    pub local: RepoState,
    pub cloud: RepoState,
}

mod transport;
use transport::command;
pub(crate) use transport::{compressed_script_command, script_command};

async fn probe(command: tokio::process::Command) -> RepoState {
    probe_with_timeout(command, Duration::from_secs(12)).await
}

/// Read a specific workspace without consulting the active TUI attachment.
/// Used by selected-session previews on their background loader thread.
pub(crate) async fn probe_workspace(
    host: Option<&str>,
    config: Option<&std::path::Path>,
    dir: &str,
) -> RepoState {
    if dir.is_empty() || host.is_some_and(|host| host.is_empty() || host.starts_with('-')) {
        return RepoState::Unavailable;
    }
    probe(command(host, config, dir)).await
}

async fn probe_with_timeout(command: tokio::process::Command, deadline: Duration) -> RepoState {
    match bounded_output_for(command, deadline, 1024 * 1024, WorkspaceOperation::GitProbe).await {
        Some((status, _)) if status.code() == Some(42) => RepoState::NoRepository,
        Some((status, bytes)) if status.success() => parse(&bytes)
            .map(RepoState::Ready)
            .unwrap_or(RepoState::Unavailable),
        _ => RepoState::Unavailable,
    }
}

/// Fixed vocabulary only: never include paths, commands, hosts, or session content.
#[derive(Clone, Copy)]
pub(crate) enum WorkspaceOperation {
    GitProbe,
    InventoryPrepare,
    InventoryProjection,
    Preview,
    CloudStatus,
    CloudStatusDirectories,
}

impl WorkspaceOperation {
    fn label(self) -> &'static str {
        match self {
            Self::GitProbe => "git_probe",
            Self::InventoryPrepare => "inventory_prepare",
            Self::InventoryProjection => "inventory_projection",
            Self::Preview => "preview",
            Self::CloudStatus => "cloud_status",
            Self::CloudStatusDirectories => "cloud_status_directories",
        }
    }
}

#[cfg(test)]
pub(crate) async fn bounded_output(
    command: tokio::process::Command,
    deadline: Duration,
    limit: usize,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    bounded_output_for(command, deadline, limit, WorkspaceOperation::GitProbe).await
}

pub(crate) async fn bounded_output_for(
    mut command: tokio::process::Command,
    deadline: Duration,
    limit: usize,
    operation: WorkspaceOperation,
) -> Option<(std::process::ExitStatus, Vec<u8>)> {
    let mut timing = super::cloud_latency::Span::new("workspace_command");
    timing.operation(operation.label());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
        #[cfg(target_os = "linux")]
        {
            let parent = std::process::id();
            // Kill SSH and git even when the UI exits without running Drop.
            // SAFETY: the hook only calls async-signal-safe jcode_sys wrappers.
            unsafe {
                command.as_std_mut().pre_exec(move || {
                    jcode_sys::set_parent_death_signal(libc::SIGKILL)?;
                    if jcode_sys::getppid() as u32 != parent {
                        jcode_sys::raise(libc::SIGKILL);
                        return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
                    }
                    Ok(())
                });
            }
        }
    }
    command
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let Ok(mut child) = command.spawn() else {
        return None;
    };
    let _process_group = stderr_timing::ProcessGroup(child.id());
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let result = tokio::time::timeout(deadline, async {
        let output = async {
            let mut bytes = Vec::new();
            stdout
                .take(limit.saturating_add(1) as u64)
                .read_to_end(&mut bytes)
                .await
                .ok()?;
            if bytes.len() > limit {
                return None;
            }
            let status = child.wait().await.ok()?;
            Some((status, bytes))
        };
        let diagnostics = async {
            stderr_timing::drain(stderr, |record| crate::logging::info(&record)).await;
            Ok::<(), ()>(())
        };
        // No detached reader can outlive cancellation or this deadline. An
        // oversized stdout cancels the stderr drain immediately.
        match tokio::try_join!(async { output.await.ok_or(()) }, diagnostics) {
            Ok((output, ())) => Some(output),
            Err(()) => None,
        }
    })
    .await;
    match result {
        Ok(Some(output)) => {
            timing.finish(if output.0.success() { "ok" } else { "error" });
            Some(output)
        }
        result => {
            timing.finish(if result.is_err() { "timeout" } else { "error" });
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                // Own process group only, including ProxyCommand descendants.
                if let Err(error) = jcode_sys::kill(-(pid as i32), libc::SIGKILL)
                    && error.raw_os_error() != Some(libc::ESRCH)
                {
                    crate::logging::warn(&format!(
                        "Failed to stop cloud git process group: {error}"
                    ));
                }
            }
            if let Err(error) = child.kill().await {
                crate::logging::debug(&format!("Failed to stop cloud git child: {error}"));
            }
            if let Err(error) = child.wait().await {
                crate::logging::debug(&format!("Failed to reap cloud git child: {error}"));
            }
            None
        }
    }
}

fn parse(bytes: &[u8]) -> Option<GitInfo> {
    let mut fields = bytes.splitn(5, |b| *b == 0);
    if fields.next()? != b"jcode-git-v1" {
        return None;
    }
    let root = String::from_utf8_lossy(fields.next()?).into_owned();
    let branch = String::from_utf8_lossy(fields.next()?).into_owned();
    let counts = String::from_utf8_lossy(fields.next()?);
    let mut counts = counts.split_whitespace();
    let mut info = GitInfo {
        repo_root: Some(root.into()),
        branch,
        ahead: counts.next()?.parse().ok()?,
        behind: counts.next()?.parse().ok()?,
        ..Default::default()
    };
    let mut records = fields.next()?.split(|b| *b == 0);
    loop {
        let record = records.next()?;
        if record.is_empty() {
            break;
        }
        if record.len() < 4 || record[2] != b' ' {
            return None;
        }
        let x = record[0];
        let y = record[1];
        if x == b'?' {
            info.untracked += 1;
        } else {
            if x != b' ' {
                info.staged += 1;
            }
            if y != b' ' {
                info.modified += 1;
            }
        }
        let path = String::from_utf8_lossy(&record[3..]).into_owned();
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            records.next()?;
        }
        info.dirty_total += 1;
        if info.dirty_files.len() < 10 {
            info.dirty_files.push(DirtyFile::new(
                super::app::helpers::porcelain_status_letter(x, y),
                path,
            ));
        }
    }
    let numstat = records.collect::<Vec<_>>().join(&0);
    let text = String::from_utf8_lossy(&numstat);
    let stats = super::app::helpers::parse_numstat(&text);
    for (added, removed) in stats.values() {
        info.added_total += added.unwrap_or(0);
        info.removed_total += removed.unwrap_or(0);
    }
    for file in &mut info.dirty_files {
        if let Some(&(added, removed)) = stats.get(&file.path) {
            file.added = added;
            file.removed = removed;
        }
    }
    Some(info)
}

static CLIENT_FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn probe_wake() -> &'static tokio::sync::Notify {
    static WAKE: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

/// Each probe spawns a shell and git (plus ssh for the cloud side). A
/// backgrounded window shows nothing, so it only needs a slow safety refresh;
/// regaining focus or a repo-mutating tool wakes the workers immediately.
#[cfg(not(test))]
fn probe_period() -> Duration {
    // Seed once from the state carried across a client re-exec, so a window
    // that was already in the background keeps the slow period.
    static SEED: std::sync::Once = std::sync::Once::new();
    SEED.call_once(|| {
        if !crate::tui::focus_carryover::initial_focus() {
            CLIENT_FOCUSED.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    });
    if CLIENT_FOCUSED.load(std::sync::atomic::Ordering::Relaxed) {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(120)
    }
}

pub(crate) fn note_client_focus(focused: bool) {
    let was = CLIENT_FOCUSED.swap(focused, std::sync::atomic::Ordering::Relaxed);
    if focused && !was {
        refresh_soon();
    }
}

/// Re-probe both repos now instead of at the next period.
pub(crate) fn refresh_soon() {
    probe_wake().notify_waiters();
}

/// Sleep until the next SSH probe is due: the focus-dependent period, or an
/// earlier wake from focus regain or a repo-mutating tool.
#[cfg(not(test))]
pub(crate) async fn wait_for_next_probe() {
    let _ = tokio::time::timeout(probe_period(), probe_wake().notified()).await;
}

/// Starts exactly two independent workers for this attach. No shared cache
/// with the ordinary local status-line probe, and no stale success on failure.
#[cfg(not(test))]
pub(crate) fn gather() -> Option<DualGitInfo> {
    let host = super::ssh_remote_host()?;
    if host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    static CACHE: OnceLock<Arc<Mutex<DualGitInfo>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        let cache = Arc::new(Mutex::new(DualGitInfo {
            local_is_source: jcode_env::var("JCODE_SSH_LOCAL_IS_SOURCE").as_deref() == Ok("1"),
            ..Default::default()
        }));
        let local = jcode_env::var("JCODE_SSH_LOCAL_WORKING_DIR").ok();
        let remote = jcode_env::var("JCODE_SSH_WORKING_DIR").ok();
        let config = jcode_env::var_os("JCODE_SSH_CONFIG").map(PathBuf::from);
        for (is_cloud, dir) in [(false, local), (true, remote)] {
            let cache = cache.clone();
            let host = host.clone();
            let config = config.clone();
            std::thread::spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    loop {
                        let state = if let Some(dir) = &dir {
                            probe(command(
                                is_cloud.then_some(host.as_str()),
                                config.as_deref(),
                                dir,
                            ))
                            .await
                        } else {
                            RepoState::Unavailable
                        };
                        let changed = {
                            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                            let slot = if is_cloud {
                                &mut guard.cloud
                            } else {
                                &mut guard.local
                            };
                            let changed = *slot != state;
                            *slot = state;
                            changed
                        };
                        if changed {
                            crate::bus::Bus::global()
                                .publish(crate::bus::BusEvent::GitInfoRefreshed);
                        }
                        wait_for_next_probe().await;
                    }
                });
            });
        }
        cache
    });
    Some(cache.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

#[cfg(test)]
pub(crate) fn gather() -> Option<DualGitInfo> {
    None
}

#[cfg(test)]
mod tests;
