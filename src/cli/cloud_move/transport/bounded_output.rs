// Purpose: Run a command to its deadline and collect both output pipes.
// Invariants: Both pipes are drained during the wait, so a full pipe cannot block the command.
// Outbound module/file tree:
// src/cli/cloud_move/transport/bounded_output.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── src/cli/cloud_session_ops.rs
use anyhow::{Context, Result};
use std::process::Command;

// Drain both pipes during the wait. An inspection can block on output as well as SSH.
pub(super) fn output_before(
    command: Command,
    deadline: std::time::Instant,
) -> Result<std::process::Output> {
    use super::super::ops::WaitTimeout;
    use tokio::io::AsyncReadExt;
    // The synchronous cloud command can itself run inside the CLI's Tokio runtime.
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async move {
                if std::time::Instant::now() >= deadline {
                    return Err(WaitTimeout.into());
                }
                let mut command = tokio::process::Command::from(command);
                #[cfg(unix)]
                command.process_group(0);
                let mut child = command.kill_on_drop(true).spawn()?;
                // A wrapper can exit before its descendants close the pipes.
                #[cfg(unix)]
                let group = child.id();
                let mut stdout = child.stdout.take().context("missing cloud stdout")?;
                let mut stderr = child.stderr.take().context("missing cloud stderr")?;
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let result = tokio::time::timeout_at(deadline.into(), async {
                    tokio::try_join!(
                        child.wait(),
                        stdout.read_to_end(&mut out),
                        stderr.read_to_end(&mut err)
                    )
                })
                .await;
                if let Ok(Ok((status, _, _))) = result {
                    return Ok(std::process::Output {
                        status,
                        stdout: out,
                        stderr: err,
                    });
                }
                #[cfg(unix)]
                if let Some(pid) = group
                    && let Err(error) = jcode_sys::kill(-(pid as i32), libc::SIGKILL)
                    && error.raw_os_error() != Some(libc::ESRCH)
                {
                    crate::logging::warn(&format!(
                        "Could not stop cloud inspection group: {error}"
                    ));
                }
                if let Err(error) = child.start_kill() {
                    crate::logging::warn(&format!(
                        "Could not stop cloud inspection child: {error}"
                    ));
                }
                child.wait().await?;
                match result {
                    Ok(Err(error)) => Err(error.into()),
                    _ => Err(WaitTimeout.into()),
                }
            })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("cloud inspection thread panicked"))?
}
