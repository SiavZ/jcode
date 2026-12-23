// Purpose: Submit bounded hook requests and run shell hooks with piped input and captured output on the worker.
// Invariants: Require a matching reply, finish stdin delivery and terminate and reap the Unix process group on cancellation.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/transport.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: sh [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// └── crates/jcode-app-core/src/tool/remote_exec_tests.rs
use super::*;

/// Keep hooks in the execution environment. Bound both process execution and
/// delivery so an older worker that silently ignores the request cannot hang.
pub async fn run_hook(
    session_id: &str,
    command: &str,
    stdin_json: &str,
    working_dir: Option<PathBuf>,
    timeout_ms: u64,
) -> Result<RemoteHookOutcome> {
    let (client, configured_dir) = client_for(session_id).await?;
    let timeout_ms = timeout_ms.clamp(100, BACKGROUND_COMMAND_TIMEOUT_MS);
    let mut request = client.submit(Frame::RunHook {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        command: command.into(),
        stdin_json: stdin_json.into(),
        working_dir: configured_dir.or(working_dir),
        timeout_ms,
    })?;
    let limit = std::time::Duration::from_millis(timeout_ms + 5_000);
    let Frame::HookResult { outcome, .. } = request
        .recv(limit)
        .await
        .context("remote hook outcome unknown")?
    else {
        anyhow::bail!("wrong worker hook response");
    };
    Ok(outcome)
}

// The caller keeps the leader unreaped until output is drained, so its PID
// cannot be recycled while this guard can still signal the group.
#[cfg(unix)]
struct HookGroup(Option<tokio::process::Child>);

#[cfg(unix)]
impl Drop for HookGroup {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take()
            && let Some(id) = child.id()
        {
            if let Err(error) = jcode_sys::kill_group(id as i32, libc::SIGKILL)
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                crate::logging::warn("Could not terminate remote hook process group");
            }
            // Aborting the request drops its future. Keep an explicit waiter:
            // Tokio orphan cleanup need not run while a peer hook stays live.
            tokio::spawn(async move {
                if child.wait().await.is_err() {
                    crate::logging::warn("Could not reap remote hook process");
                }
            });
        }
    }
}

pub(super) async fn execute_worker_hook(
    command: &str,
    stdin_json: &str,
    working_dir: Option<PathBuf>,
    timeout_ms: u64,
) -> RemoteHookOutcome {
    let mut cmd = jcode_env::tokio_command("sh");
    cmd.arg("-c")
        .arg(command)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let Ok(child) = cmd.spawn() else {
        return RemoteHookOutcome {
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("failed to spawn hook command `{command}`"),
            timed_out: false,
        };
    };
    #[cfg(unix)]
    let mut group = HookGroup(Some(child));
    #[cfg(not(unix))]
    let mut child = child;
    let timeout =
        std::time::Duration::from_millis(timeout_ms.clamp(100, BACKGROUND_COMMAND_TIMEOUT_MS));
    let complete = async {
        use tokio::io::AsyncReadExt;
        #[cfg(unix)]
        let child = group.0.as_mut().context("hook child unavailable")?;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut out = child.stdout.take().context("hook stdout unavailable")?;
        let mut err = child.stderr.take().context("hook stderr unavailable")?;
        let stdin = child.stdin.take();
        let input = async move {
            if let Some(mut stdin) = stdin {
                stdin.write_all(stdin_json.as_bytes()).await?;
                stdin.shutdown().await?;
            }
            Ok::<_, std::io::Error>(())
        };
        tokio::try_join!(
            async { input.await.context("failed to write hook input") },
            async {
                out.read_to_end(&mut stdout)
                    .await
                    .context("read hook stdout")
            },
            async {
                err.read_to_end(&mut stderr)
                    .await
                    .context("read hook stderr")
            },
        )?;
        let status = child.wait().await?;
        Ok::<_, anyhow::Error>(RemoteHookOutcome {
            exit_code: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            timed_out: false,
        })
    };
    match tokio::time::timeout(timeout, complete).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => RemoteHookOutcome {
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("hook execution failed: {err:#}"),
            timed_out: false,
        },
        Err(_) => RemoteHookOutcome {
            exit_code: 124,
            stdout: String::new(),
            stderr: format!("hook timed out after {}ms", timeout.as_millis()),
            timed_out: true,
        },
    }
}
