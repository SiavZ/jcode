//! Purpose: Run hook subprocess interactions under one deadline with bounded output capture.
//! Invariants: Stdin, output draining and exit share a deadline; Unix owned groups are killed on completion or cancellation.
//! Outbound module/file tree:
//! crates/jcode-base/src/hooks/process.rs
//! ├── crates/jcode-base/src/hooks/process_tests.rs
//! ├── external: libc [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/hooks/process.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/hooks/feedback.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks.rs
//! └── crates/jcode-base/src/hooks/process_tests.rs
use std::io;
use std::process::{Command, Output, Stdio};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

pub(super) const OUTPUT_LIMIT: usize = 1024 * 1024;

struct Group(Option<u32>);
impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: kill takes integer arguments; this child led the group we spawned.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
    }
}

async fn capture(mut pipe: impl AsyncRead + Unpin, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let count = pipe.read(&mut chunk).await?;
        if count == 0 {
            return Ok(bytes);
        }
        let keep = count.min(limit.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&chunk[..keep]);
    }
}

pub(super) async fn run(command: Command, input: &[u8], budget: Duration) -> io::Result<Output> {
    let mut output = run_with_limit(command, input, budget, OUTPUT_LIMIT).await?;
    output.stdout.truncate(OUTPUT_LIMIT);
    Ok(output)
}

/// One extra retained byte distinguishes an exact-size document from overflow.
pub(super) async fn run_with_limit(
    mut command: Command,
    input: &[u8],
    budget: Duration,
    stdout_limit: usize,
) -> io::Result<Output> {
    let deadline = tokio::time::Instant::now() + budget;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let mut child = command.spawn()?;
    let _group = Group(child.id());
    let missing_pipe = || io::Error::other("hook child pipe unavailable");
    let mut stdin = child.stdin.take().ok_or_else(missing_pipe)?;
    let stdout = child.stdout.take().ok_or_else(missing_pipe)?;
    let stderr = child.stderr.take().ok_or_else(missing_pipe)?;
    let result = tokio::time::timeout_at(deadline, async {
        let write = async {
            // Hooks may intentionally exit without consuming their input.
            if let Err(error) = stdin.write_all(input).await {
                crate::logging::debug(&format!("Hook input was not consumed: {error}"));
            }
            drop(stdin);
        };
        let ((), stdout, stderr, status) = tokio::join!(
            write,
            capture(stdout, stdout_limit.saturating_add(1)),
            capture(stderr, OUTPUT_LIMIT),
            child.wait()
        );
        Ok(Output {
            status: status?,
            stdout: stdout?,
            stderr: stderr?,
        })
    })
    .await;
    match result {
        Ok(output) => output,
        Err(_) => {
            // Kill the group before waiting so inherited pipes cannot hold us.
            drop(_group);
            if let Err(error) = child.kill().await {
                crate::logging::debug(&format!("Hook child kill after deadline: {error}"));
            }
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "hook interaction deadline exceeded",
            ))
        }
    }
}

#[cfg(all(test, unix))]
#[path = "process_tests.rs"]
mod tests;
