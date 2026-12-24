// Purpose: Wake the managed machine and wait until it is ready.
// Invariants: The wait has a deadline.
// Outbound module/file tree:
// src/cli/cloud_managed/connect.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_managed/control_api.rs
// └── src/cli/cloud_managed/ssh_config.rs
use anyhow::{Context, Result, bail};
use std::time::Instant;

use super::control_api::{Reply, request};
use super::ssh_config::{key_path, ssh_args};
use super::{POLL_INTERVAL, PROVISION_DEADLINE};

fn public_key() -> Result<String> {
    ssh_args()?;
    let path = key_path()?.with_extension("pub");
    Ok(std::fs::read_to_string(&path)
        .with_context(|| format!("read {}", path.display()))?
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" "))
}

fn timed_managed_stage<T>(stage: &str, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let result = operation();
    crate::logging::info(&format!(
        "cloud prepare: {stage} took {}ms (ok={})",
        start.elapsed().as_millis(),
        result.is_ok()
    ));
    result
}

/// Once the machine is waking, a poll that cannot reach the API must not end
/// the wait. The deadline still does.
pub(super) fn keep_polling(result: Result<Reply>, waking: bool) -> Result<Reply> {
    match result {
        Err(error) if waking && error.chain().any(|cause| cause.is::<reqwest::Error>()) => {
            Ok(Reply {
                message: Some(format!("{error}. Retrying…")),
                ..Default::default()
            })
        }
        other => other,
    }
}

/// Create or wake the machine and wait until it accepts this client's key.
/// `progress` receives each distinct status message.
pub(crate) fn connect(progress: &mut dyn FnMut(&str)) -> Result<Reply> {
    connect_unless(progress, &|| false)
}

/// [`connect`], giving up as soon as `abandoned` reports that nobody is
/// waiting for the result any more.
pub(super) fn connect_unless(
    progress: &mut dyn FnMut(&str),
    abandoned: &dyn Fn() -> bool,
) -> Result<Reply> {
    let key = timed_managed_stage("cloud client key preparation", public_key)?;
    let deadline = Instant::now() + PROVISION_DEADLINE;
    let mut last = String::new();
    let mut waking = false;
    loop {
        let reply = timed_managed_stage("cloud connect API request", || {
            request(
                "POST",
                "cloud/host/connect",
                Some(serde_json::json!({ "public_key": key })),
            )
        });
        let reply = keep_polling(reply, waking)?;
        waking = true;
        if reply.ready {
            return Ok(reply);
        }
        let message = reply
            .message
            .clone()
            .unwrap_or_else(|| format!("Jcode Cloud machine is {}…", reply.state));
        if message != last {
            progress(&message);
            last = message;
        }
        if Instant::now() >= deadline {
            bail!("Jcode Cloud machine did not become ready in time. Retry to keep waiting.");
        }
        if abandoned() {
            bail!("the SSH client that asked for this connection is gone");
        }
        timed_managed_stage("cloud wake poll wait", || {
            std::thread::sleep(POLL_INTERVAL);
            Ok(())
        })?;
    }
}
