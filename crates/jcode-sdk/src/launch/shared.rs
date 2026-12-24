// Purpose: Select and start the shared runtime and its bridge, then wait for the requested socket.
// Invariants: Only the default local sockets and an absolute executable can trigger an upgrade offer. Readiness polling is bounded.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/launch/options.rs
// ├── crates/jcode-sdk/src/launch_upgrade.rs
// ├── crates/jcode-sdk/src/process.rs
// ├── crates/jcode-transport/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/diagnostics.rs
// ├── crates/jcode-sdk/src/launch.rs
// └── crates/jcode-sdk/src/launch_tests.rs
use super::*;

/// Whether anything is listening on a socket path.
pub fn socket_accepts(path: &Path) -> bool {
    jcode_transport::is_socket_path(path)
}

/// Start the user's shared daemon and API bridge if necessary.
pub fn ensure_runtime(options: &LaunchOptions, progress: &Progress<'_>) -> Result<()> {
    let api = options
        .api_socket
        .clone()
        .unwrap_or_else(jcode_harness_api::api_socket_path);
    let jcode = options
        .binary
        .clone()
        .unwrap_or_else(|| sibling_exe("jcode"));
    let legacy = jcode_harness_api::legacy_socket_path();
    // A custom API socket may be a forwarded remote endpoint. Only the normal
    // local shared runtime can be offered our explicit packaged companion. A
    // PATH fallback is intentionally not an upgrade candidate.
    #[cfg(unix)]
    if shared_upgrade::is_local_shared(&api, &legacy, &jcode) && socket_accepts(&legacy) {
        // A new `serve` starts the session counter, but a warm daemon may
        // outlive it. Let the packaged companion check the same opt-outs and
        // singleton as cold startup, once per host, off the connection path.
        #[cfg(target_os = "macos")]
        if options.binary.is_some() {
            static CHECK_MENUBAR: std::sync::Once = std::sync::Once::new();
            CHECK_MENUBAR.call_once(|| {
                let binary = jcode.clone();
                if let Err(error) = std::thread::Builder::new()
                    .name("jcode-menubar-check".into())
                    .spawn(move || match check_menubar(&binary) {
                        Ok(status) if status.success() => (),
                        Ok(status) => eprintln!("jcode SDK menubar check exited with {status}"),
                        Err(error) => eprintln!("jcode SDK could not check the menubar: {error}"),
                    })
                {
                    progress(&format!("Could not start the menubar check: {error}"));
                }
            });
        }
        shared_upgrade::offer(&legacy, &jcode, options.start_timeout, progress);
    }
    if socket_accepts(&api) {
        return Ok(());
    }
    if !socket_accepts(&legacy) {
        progress("starting jcode runtime...");
        spawn_detached(&jcode, &["serve"]).map_err(|error| {
            Error::new(
                ErrorKind::LaunchFailed,
                format!("could not start the jcode runtime: {error}"),
            )
        })?;
        wait_for_socket(&legacy, "jcode runtime", options.start_timeout)?;
    }
    progress("starting harness API bridge...");
    let standalone_bridge = sibling_exe("jcode-harness-api-bridge");
    let (bridge, bridge_args) = shared_bridge_launch(
        &jcode,
        &standalone_bridge,
        options.binary.is_some(),
        CLI_SERVES_API_BRIDGE,
    );
    spawn_detached(bridge, bridge_args).map_err(|error| {
        Error::new(
            ErrorKind::LaunchFailed,
            format!("could not start the harness API bridge: {error}"),
        )
    })?;
    wait_for_socket(&api, "harness API bridge", options.start_timeout)
}

/// Whether the `jcode` CLI on this platform has the `api-bridge` subcommand.
/// It is compiled for Unix only, so elsewhere `jcode api-bridge` exits on an
/// unknown subcommand and no API socket ever appears.
const CLI_SERVES_API_BRIDGE: bool = cfg!(unix);

/// Keep the bridge aligned with the selected runtime. An old standalone left
/// beside Desktop must not silently disable newer routing and identity support.
/// Standalone-only bundles remain supported when no CLI companion was selected.
///
/// Where the CLI cannot serve the bridge (Windows), the packaged standalone is
/// the only bridge there is, so it wins whenever it exists. Preferring the CLI
/// there left Desktop waiting for a socket that nothing was going to create.
pub(super) fn shared_bridge_launch<'a>(
    jcode: &'a Path,
    standalone: &'a Path,
    explicit_runtime: bool,
    cli_serves_bridge: bool,
) -> (&'a Path, &'static [&'static str]) {
    if !cli_serves_bridge && standalone.is_file() {
        return (standalone, &[]);
    }
    if explicit_runtime || jcode.is_file() || !standalone.is_file() {
        (jcode, &["api-bridge"])
    } else {
        (standalone, &[])
    }
}

fn spawn_detached(program: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut command = jcode_env::command(program);
    command
        .args(args)
        .env_remove("CLAUDE_CODE_FORK_SUBAGENT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A GUI host (Jcode Desktop) has no console to share, so each
    // console-subsystem child would open its own window. CREATE_NO_WINDOW
    // gives the daemon a hidden console its own children inherit, and a new
    // process group keeps the host's Ctrl+C or exit from reaching it.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | crate::process::CREATE_NO_WINDOW);
    }
    command.spawn().map(drop)
}

/// Block until `path` accepts connections, or the timeout expires.
pub fn wait_for_socket(path: &Path, what: &str, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    // Runtime startup normally takes only a few milliseconds after the first
    // failed dial. A fixed 100ms sleep therefore imposed almost exactly 100ms
    // of artificial latency on every cold desktop launch. Start aggressively,
    // then back off so a genuinely broken runtime still costs little CPU while
    // we wait for the diagnostic timeout.
    let mut retry_delay = Duration::from_millis(2);
    const MAX_RETRY_DELAY: Duration = Duration::from_millis(25);
    while Instant::now() < deadline {
        if socket_accepts(path) {
            return Ok(());
        }
        std::thread::sleep(retry_delay.min(deadline.saturating_duration_since(Instant::now())));
        retry_delay = (retry_delay * 2).min(MAX_RETRY_DELAY);
    }
    Err(Error::new(
        ErrorKind::LaunchFailed,
        format!("timed out waiting for the {what} at {}", path.display()),
    ))
}
