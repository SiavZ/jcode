// Purpose: Run claimed commands through a serverless child, synchronize the transcript and report the outcome.
// Invariants: Forward only provider and model flags, require IDs for continuations and preserve the error delay across wakeups.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_runner_events.rs
// ├── crates/jcode-base/src/mobile_runner_process.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: Jcode executable [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_runner/tests.rs
// ├── crates/jcode-base/src/mobile_runner_events_tests.rs
// └── crates/jcode-base/src/mobile_runner_poll_tests.rs
use super::*;
use crate::subscription_api;

/// Keep the cloud host's idle-poweroff guard from stopping the VM while a
/// daemon session is mid-turn without an SSH client attached. The host's
/// `idle.sh` treats a marker touched within 5 minutes as busy. Only touches,
/// never removes: staleness releases it, and the mobile runner owns removal.
pub fn touch_cloud_activity_marker() {
    if !is_cloud_machine() {
        return;
    }
    if let Some(path) = busy_marker()
        && let Err(error) = jcode_storage::touch_stamp(&path)
    {
        crate::logging::warn(&format!("cloud activity marker update failed: {error}"));
    }
}

fn busy_marker() -> Option<PathBuf> {
    match crate::storage::jcode_dir() {
        Ok(directory) => Some(directory.join("mobile-runner-busy")),
        Err(error) => {
            crate::logging::warn(&format!("mobile runner busy marker unavailable: {error:#}"));
            None
        }
    }
}

/// `--provider`/`--model` flags from this process's command line.
pub fn inherited_provider_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--provider" | "-p" | "--model" | "-m" => {
                if let Some(value) = iter.next() {
                    out.push(arg);
                    out.push(value);
                }
            }
            _ if arg.starts_with("--provider=") || arg.starts_with("--model=") => out.push(arg),
            _ => {}
        }
    }
    out
}

/// Cloud mobile commands must never inherit a local-runtime opt-out from the
/// service process. The legacy `jcode` provider is the cloud service's bootstrap
/// identity, not a BYOK vault provider, so let the gateway select an account.
pub(super) fn cloud_turn_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let inherited = inherited_provider_args(args);
    let mut out = vec!["--serverless".to_string()];
    let mut iter = inherited.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--provider" | "-p" => {
                if let Some(provider) = iter.next() {
                    out.push(arg);
                    out.push(if provider == "jcode" {
                        "auto".into()
                    } else {
                        provider
                    });
                }
            }
            "--provider=jcode" => out.push("--provider=auto".into()),
            _ => out.push(arg),
        }
    }
    out
}

async fn run_turn(command: &MobileCommand, session_id: Option<&str>) -> Result<String> {
    anyhow::ensure!(
        command.images.is_empty(),
        "attachments require a live computer session"
    );
    let exe = std::env::current_exe().context("locating jcode executable")?;
    let mut cmd = jcode_env::tokio_command(exe);
    // Inference belongs to the shared runtime even when the service itself is
    // a legacy local daemon. Gateway/auth failures must fail the command.
    cmd.args(cloud_turn_args(std::env::args()))
        .env("JCODE_SERVERLESS_VAULT_READ_ONLY", "1");
    if matches!(command.kind.as_str(), "message" | "transfer") {
        let id = session_id.context("continuation without session")?;
        cmd.arg("--resume").arg(id);
    }
    cmd.arg("run").arg("--ndjson").arg(&command.text);
    cmd.current_dir(workspace_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    timed_stage(
        "turn",
        process::run(
            cmd,
            session_id,
            busy_marker(),
            TURN_TIMEOUT,
            BUSY_TOUCH_INTERVAL,
        ),
    )
    .await
}

/// Claim and run at most one queued command. Returns whether one ran.
pub async fn run_one(client: &reqwest::Client) -> Result<bool> {
    let key = crate::subscription_catalog::configured_api_key()
        .context("no Jcode account credential is configured")?;
    let base = subscription_api::configured_api_base()
        .trim_end_matches('/')
        .to_string();
    let claimed = timed_stage("claim", claim(client, &base, &key)).await?;
    let Some(command) = claimed else {
        return Ok(false);
    };
    if let Some(duration_ms) = command.queue_wait_ms() {
        crate::logging::info(&format!(
            "[CLOUD_TIMING] operation=mobile_runner stage=queue_wait outcome=ok duration_ms={duration_ms}"
        ));
    }
    let outcome = async {
        let session_id = match command.kind.as_str() {
            "transfer" => Some(
                import_local_session(
                    client,
                    &base,
                    &key,
                    command
                        .session_id
                        .as_deref()
                        .context("transfer without session")?,
                )
                .await?,
            ),
            "message" => Some(
                command
                    .session_id
                    .clone()
                    .context("message without session")?,
            ),
            "create" => None,
            _ => anyhow::bail!("unknown mobile command kind"),
        };
        run_turn(&command, session_id.as_deref()).await
    }
    .await;
    let sync_result = timed_stage("sync", mobile_sync::sync_once(client)).await;
    if let Err(error) = sync_result {
        crate::logging::warn(&format!("mobile runner transcript sync failed: {error:#}"));
    }
    timed_stage(
        "complete",
        complete(client, &base, &key, &command.command_id, &outcome),
    )
    .await?;
    outcome.map(|_| true)
}

/// Turn mobile sync on so cloud sessions reach the phone.
pub fn ensure_sync_enabled() {
    let mut state = mobile_sync::load_state();
    if !state.enabled {
        state.enabled = true;
        if let Err(error) = mobile_sync::save_state(&state) {
            crate::logging::warn(&format!("mobile runner could not enable sync: {error:#}"));
        }
    }
}

pub(super) trait PollWait {
    fn wait(&mut self, delay: Duration) -> impl std::future::Future<Output = ()> + Send;
}

impl PollWait for events::Wakeups {
    async fn wait(&mut self, delay: Duration) {
        events::Wakeups::wait(self, delay).await;
    }
}

#[cfg(test)]
struct SleepWait;

#[cfg(test)]
impl PollWait for SleepWait {
    async fn wait(&mut self, delay: Duration) {
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
pub(super) async fn poll_commands<F, Fut>(run: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<bool>>,
{
    poll_commands_with_wait(run, SleepWait).await;
}

pub(super) async fn poll_commands_with_wait<F, Fut, W>(mut run: F, mut wait: W)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<bool>>,
    W: PollWait,
{
    loop {
        let delay = match run().await {
            // A completed command is evidence of activity. Drain existing work
            // without another five-second gap, then return to normal idle load.
            Ok(true) => continue,
            Ok(false) => POLL_INTERVAL,
            Err(error) => {
                crate::logging::warn(&format!("mobile runner: {error:#}"));
                Duration::from_secs(20)
            }
        };
        let mut timing = StageTimer::new("pollwait");
        wait.wait(delay).await;
        timing.outcome = "ok";
    }
}

/// Background loop for the daemon on a Jcode Cloud machine.
pub fn spawn_cloud_runner() {
    if !is_cloud_machine() {
        return;
    }
    ensure_sync_enabled();
    tokio::spawn(async move {
        let client = reqwest::Client::new();
        poll_commands_with_wait(|| run_one(&client), events::spawn()).await;
    });
}
