// Purpose: Run checkout commands with bounded output, process lifetime and structured exit reports.
// Invariants: Remove inherited workspace wrappers, drain both pipes and terminate the private Unix process group on drop.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev/process.rs
// ├── crates/jcode-env/src/process.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev/process.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev.rs
// └── crates/jcode-app-core/src/tool/desktop_selfdev_tests.rs
use crate::tool::ToolOutput;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct CommandSpec {
    pub(super) program: String,
    pub(super) args: Vec<String>,
    pub(super) note: String,
}

pub(super) const OUTPUT_LIMIT: usize = 64 * 1024;

pub(super) async fn bounded_output(mut reader: impl AsyncRead + Unpin) -> Result<String> {
    let mut kept = Vec::new();
    let mut buf = [0; 8192];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let take = n.min(OUTPUT_LIMIT - kept.len());
        kept.extend_from_slice(&buf[..take]);
        truncated |= take < n;
    }
    let mut text = String::from_utf8_lossy(&kept).into_owned();
    if truncated {
        text.push_str("\n[output truncated after 64 KiB]");
    }
    Ok(text)
}

// Kill the entire private process group on timeout or cancellation, including Xvfb/compiler descendants.
struct ProcessGroup(u32);
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Err(error) = jcode_sys::kill(-(self.0 as i32), libc::SIGKILL)
            && error.raw_os_error() != Some(libc::ESRCH)
        {
            crate::logging::warn("Could not terminate Desktop process group");
        }
    }
}

pub(super) async fn run_command(
    root: &Path,
    spec: CommandSpec,
    timeout: u64,
) -> Result<ToolOutput> {
    Ok(ToolOutput::new(
        run_command_status(root, spec, timeout).await?.1,
    ))
}

pub(super) async fn run_command_status(
    root: &Path,
    spec: CommandSpec,
    timeout: u64,
) -> Result<(bool, String)> {
    let mut command = jcode_env::tokio_command(&spec.program);
    command
        .args(&spec.args)
        // The Desktop checkout's .cargo/config.toml supplies its own
        // metadata-neutral rustc wrapper. An inherited workspace wrapper (for
        // example from Jcode's dev_cargo.sh) would be hashed into Desktop's
        // workspace crate metadata and split the hot-reload plugin ABI from
        // the running host, so never pass one through.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Start {} in {}", spec.program, root.display()))?;
    let _group = ProcessGroup(child.id().context("Missing child PID")?);
    let stdout = child.stdout.take().context("Missing stdout")?;
    let stderr = child.stderr.take().context("Missing stderr")?;
    let result = tokio::time::timeout(Duration::from_secs(timeout), async {
        tokio::try_join!(
            async { child.wait().await.map_err(anyhow::Error::from) },
            bounded_output(stdout),
            bounded_output(stderr)
        )
    })
    .await;
    let (status, stdout, stderr) = match result {
        Ok(result) => result?,
        Err(_) => bail!(
            "Desktop command timed out after {timeout}s. Its private process group was terminated. Use bash/background from {} for longer jobs.",
            root.display()
        ),
    };
    Ok((
        status.success(),
        serde_json::to_string_pretty(&json!({
            "program":spec.program,"args":spec.args,"cwd":root,"note":spec.note,
            "success":status.success(),"exit_code":status.code(),"stdout":stdout,"stderr":stderr
        }))?,
    ))
}
