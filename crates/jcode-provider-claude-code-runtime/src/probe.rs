// Purpose: Probe Claude identity, usage and available models with bounded prompt-free CLI requests.
// Invariants: Serialize probes, scope the cache to the binary and instance, and retain prior models on failure.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/usage.rs
// ├── external: anyhow [runtime]
// ├── external: claude [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// └── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
use super::*;

/// Identity probe cache lifetime.
const PROBE_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// Identity probe deadline.
const PROBE_TIMEOUT: Duration = Duration::from_secs(25);
/// How long the probe waits for `get_usage` after `initialize` answered.
const PROBE_USAGE_TIMEOUT: Duration = Duration::from_secs(8);
/// Model ids offered before the CLI reported its own list (an offline
/// fallback, not an allowlist: discovery replaces it per instance).
pub(super) const FALLBACK_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-fable-5-2",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
];

/// Identity reported by an init-only probe.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaudeCodeIdentity {
    pub email: Option<String>,
    pub subscription: Option<String>,
    pub organization: Option<String>,
    pub models: Vec<String>,
    /// Subscription usage windows from `get_usage`. Empty with
    /// `answered == false` when the CLI does not support the request or did
    /// not answer in time.
    pub usage: usage::ClaudeCodeUsage,
}

/// Run an init-only probe child for `instance`: `initialize`, then
/// `get_usage`. No prompt is written and no tokens are used. User hooks,
/// remote MCP servers and IDE auto-connect are disabled for the probe.
pub async fn probe_instance(
    settings: &ClaudeCodeSettings,
    instance: &ClaudeCodeInstance,
) -> Result<ClaudeCodeIdentity> {
    let instance = &settings::with_account_token(instance.clone()).await?;
    let mut command = jcode_env::tokio_command(settings.resolved_binary());
    command
        .args(settings::build_probe_argv(&settings.setting_sources))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    settings::apply_instance_env(&mut command, instance);
    command.envs(settings::probe_env_extras());
    tokio::time::timeout(PROBE_TIMEOUT, async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let mut child = command.spawn().context("start Claude Code probe")?;
        let mut stdin = child.stdin.take().context("probe stdin")?;
        let stdout = child.stdout.take().context("probe stdout")?;
        let request =
            control::control_request("probe-init", control::initialize_request(false, ""));
        stdin.write_all(format!("{request}\n").as_bytes()).await?;
        stdin.flush().await?;
        let mut identity: Option<ClaudeCodeIdentity> = None;
        let mut lines = BufReader::new(stdout).lines();
        let finish = |child: &mut tokio::process::Child| {
            if let Err(error) = child.start_kill() {
                jcode_base::logging::debug(&format!("Claude Code probe shutdown failed: {error}"));
            }
        };
        loop {
            // After `initialize`, give `get_usage` a short window: older CLIs
            // may not answer it at all.
            let next = if identity.is_some() {
                match tokio::time::timeout(PROBE_USAGE_TIMEOUT, lines.next_line()).await {
                    Ok(line) => line?,
                    Err(_) => None,
                }
            } else {
                lines.next_line().await?
            };
            let Some(line) = next else {
                finish(&mut child);
                return identity
                    .ok_or_else(|| anyhow!("Claude Code probe exited without answering"));
            };
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if value.get("type").and_then(Value::as_str) != Some("control_response") {
                continue;
            }
            let response = value.get("response");
            let request_id = response
                .and_then(|r| r.get("request_id"))
                .and_then(Value::as_str);
            let body = response
                .and_then(|r| r.get("response"))
                .unwrap_or(&Value::Null);
            match request_id {
                Some("probe-init") => {
                    if response
                        .and_then(|r| r.get("subtype"))
                        .and_then(Value::as_str)
                        != Some("success")
                    {
                        bail!("Claude Code initialization probe failed");
                    }
                    let info = InitInfo::from_response(body);
                    identity = Some(ClaudeCodeIdentity {
                        email: info.email.clone(),
                        subscription: info.subscription.clone(),
                        organization: info.organization.clone(),
                        models: info.model_ids(),
                        usage: usage::ClaudeCodeUsage::default(),
                    });
                    let usage_request = control::control_request(
                        "probe-usage",
                        serde_json::json!({"subtype": "get_usage"}),
                    );
                    stdin
                        .write_all(format!("{usage_request}\n").as_bytes())
                        .await?;
                    stdin.flush().await?;
                }
                Some("probe-usage") => {
                    let ok = response
                        .and_then(|r| r.get("subtype"))
                        .and_then(Value::as_str)
                        == Some("success");
                    if let Some(identity) = identity.as_mut()
                        && ok
                    {
                        identity.usage = usage::parse_get_usage(body);
                    }
                    drop(stdin);
                    finish(&mut child);
                    return identity
                        .ok_or_else(|| anyhow!("Claude Code probe answered out of order"));
                }
                _ => {}
            }
        }
    })
    .await
    .map_err(|_| anyhow!("Claude Code probe timed out"))?
}

/// Catalog and probe caches are keyed by CLI binary and instance, and shared
/// by every provider in the process: each daemon session builds its own
/// provider, and a new one must not start from the fallback list and re-probe
/// every account.
type CacheKey = (String, ClaudeCodeInstance);
static MODEL_CATALOGS: StdMutex<Vec<(CacheKey, Instant, Vec<String>)>> = StdMutex::new(Vec::new());
static PROBE_CACHE: StdMutex<Vec<(CacheKey, Instant, ClaudeCodeIdentity)>> =
    StdMutex::new(Vec::new());
/// One probe at a time, so a waiting caller finds the other's result cached.
static PROBE_LOCK: Mutex<()> = Mutex::const_new(());

impl ClaudeCodeProvider {
    fn cache_key(&self, instance: &ClaudeCodeInstance) -> CacheKey {
        (self.binary(), instance.clone())
    }

    pub(super) fn cache_models(&self, instance: &ClaudeCodeInstance, models: Vec<String>) {
        if models.is_empty() {
            return;
        }
        let key = self.cache_key(instance);
        let mut cache = MODEL_CATALOGS.lock().unwrap_or_else(|p| p.into_inner());
        let changed = cache
            .iter()
            .find(|(cached_key, _, _)| cached_key == &key)
            .is_none_or(|(_, _, cached)| cached != &models);
        cache.retain(|(cached_key, _, _)| cached_key != &key);
        cache.push((key, Instant::now(), models));
        drop(cache);
        if changed {
            jcode_base::bus::Bus::global().publish_models_updated();
        }
    }

    /// This instance's discovered models, else the offline fallback list.
    pub(super) fn models_for(&self, instance: &ClaudeCodeInstance) -> Vec<String> {
        let key = self.cache_key(instance);
        MODEL_CATALOGS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(cached_key, _, _)| cached_key == &key)
            .map(|(_, _, models)| models.clone())
            .unwrap_or_else(|| FALLBACK_MODELS.iter().map(|m| m.to_string()).collect())
    }

    /// Probe every instance whose catalog is stale (all of them when `force`).
    /// Only the active instance's failure is an error, returned after the
    /// others are probed; another instance that fails keeps its last good one.
    pub(super) async fn discover_models(&self, force: bool) -> Result<()> {
        let active = self.active_instance();
        let mut active_error = None;
        for instance in self.instances() {
            let key = self.cache_key(&instance);
            let fresh = MODEL_CATALOGS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .any(|(cached_key, at, _)| cached_key == &key && at.elapsed() < PROBE_CACHE_TTL);
            if fresh && !force {
                continue;
            }
            let result = self
                .probe_identity_inner(&instance, force)
                .await
                .and_then(|identity| {
                    anyhow::ensure!(
                        !identity.models.is_empty(),
                        "Claude Code returned no discoverable models"
                    );
                    Ok(())
                });
            match result {
                Err(error) if instance == active => active_error = Some(error),
                Err(error) => jcode_base::logging::warn(&format!(
                    "Claude Code model discovery failed for instance '{}': {error:#}",
                    instance.id
                )),
                Ok(()) => {}
            }
        }
        active_error.map_or(Ok(()), Err)
    }

    /// Run an init-only probe for `instance` (no prompt is sent, no tokens are
    /// used). Cached for five minutes.
    pub async fn probe_identity(
        &self,
        instance: &ClaudeCodeInstance,
    ) -> Result<ClaudeCodeIdentity> {
        self.probe_identity_inner(instance, false).await
    }

    async fn probe_identity_inner(
        &self,
        instance: &ClaudeCodeInstance,
        force: bool,
    ) -> Result<ClaudeCodeIdentity> {
        let _probe = PROBE_LOCK.lock().await;
        let key = self.cache_key(instance);
        if !force
            && let Some((_, _, cached)) = PROBE_CACHE
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .find(|(cached_key, at, _)| cached_key == &key && at.elapsed() < PROBE_CACHE_TTL)
        {
            return Ok(cached.clone());
        }
        let identity = probe_instance(&self.settings(), instance).await?;
        self.cache_models(instance, identity.models.clone());
        let mut cache = PROBE_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|(cached_key, _, _)| cached_key != &key);
        cache.push((key, Instant::now(), identity.clone()));
        Ok(identity)
    }
}
