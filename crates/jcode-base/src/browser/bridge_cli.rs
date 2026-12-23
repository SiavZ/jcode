// Purpose: Set child-specific browser routing and run bounded CLI requests against a captured endpoint.
// Invariants: Override inherited targets for explicit selections and kill overdue probes without changing the parent environment.
// Outbound module/file tree:
// crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: Browser Agent Bridge CLI [runtime]
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/probes.rs
// └── crates/jcode-base/src/browser_update.rs
use super::*;

/// Point a bridge CLI invocation at the native host of `browser`.
///
/// Every browser running the extension spawns its own host, and since bridge
/// v0.10.1 each host takes its own port (#1720). The CLI picks the host by
/// `FAB_BROWSER`. Explicit targets always override an inherited value on the
/// child command only, so concurrent sessions cannot change each other's target.
/// Untargeted invocations retain the user's environment.
pub fn apply_bridge_browser_env<C: BridgeEnv>(command: &mut C, browser: Option<&str>) {
    let endpoint = browser
        .and_then(BrowserKind::parse)
        .and_then(attested_native_host_endpoint);
    apply_bridge_browser_env_with_endpoint(command, browser, endpoint.as_ref());
}

pub(super) fn apply_bridge_browser_env_with_endpoint<C: BridgeEnv>(
    command: &mut C,
    browser: Option<&str>,
    endpoint: Option<&NativeHostEndpoint>,
) {
    #[cfg(target_os = "macos")]
    {
        // Browser-launched native hosts inherit macOS's per-user temp directory,
        // not Jcode's scratch TMPDIR. The bridge registry uses temp_dir() unless
        // an existing XDG_RUNTIME_DIR is supplied. Keep that explicit override,
        // but align the child's TMPDIR without changing the agent environment.
        command.set_env("TMPDIR", &macos_native_host_temp_dir().to_string_lossy());
    }
    if let Some(browser) = browser.filter(|b| !b.is_empty() && *b != "auto") {
        command.set_env("FAB_BROWSER", browser);
        #[cfg(target_os = "macos")]
        if BrowserKind::parse(browser).is_some() {
            // FAB_WS_URL has precedence over the bridge's permissive host
            // selector. Missing attestation must never choose another browser.
            let port = endpoint.map(|endpoint| endpoint.entry.port).unwrap_or(0);
            command.set_env("FAB_WS_URL", &format!("ws://127.0.0.1:{port}"));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = endpoint;
}

/// Both process builders jcode spawns the bridge CLI with.
pub trait BridgeEnv {
    fn set_env(&mut self, key: &str, value: &str);
}

impl BridgeEnv for std::process::Command {
    fn set_env(&mut self, key: &str, value: &str) {
        self.env(key, value);
    }
}

impl BridgeEnv for tokio::process::Command {
    fn set_env(&mut self, key: &str, value: &str) {
        self.env(key, value);
    }
}

/// Run the browser CLI with a hard timeout, killing the child if it overruns.
///
/// `Ok(None)` means the call timed out, which callers treat as "not
/// responding" so they fail fast instead of hanging.
pub(super) async fn run_browser_cli_capped(
    bin: &std::path::Path,
    args: &[&str],
    timeout: std::time::Duration,
    kind: Option<BrowserKind>,
) -> Result<Option<std::process::Output>> {
    let endpoint = kind.and_then(attested_native_host_endpoint);
    run_browser_cli_capped_with_endpoint(bin, args, timeout, kind, endpoint.as_ref()).await
}

pub(super) async fn run_browser_cli_capped_with_endpoint(
    bin: &std::path::Path,
    args: &[&str],
    timeout: std::time::Duration,
    kind: Option<BrowserKind>,
    endpoint: Option<&NativeHostEndpoint>,
) -> Result<Option<std::process::Output>> {
    let mut cmd = jcode_env::tokio_command(bin);
    // Status and capability probes address the selected host directly, never
    // a daemon inherited from another agent or browser.
    cmd.args(args)
        .kill_on_drop(true)
        .env_remove("BROWSER_SESSION");
    apply_bridge_browser_env_with_endpoint(&mut cmd, kind.map(bridge_browser_name), endpoint);

    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(output) => Ok(Some(output?)),
        Err(_) => {
            crate::logging::warn(&format!(
                "browser CLI '{}' timed out after {}s; treating the bridge as not responding",
                args.first().copied().unwrap_or("(no action)"),
                timeout.as_secs()
            ));
            Ok(None)
        }
    }
}
