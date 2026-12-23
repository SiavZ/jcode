// Purpose: Serve the harness API over a Unix socket or stdio.
// Invariants: Serverless and stdio modes wait for a daemon and never fall back to local inference.
// Outbound module/file tree:
// src/cli/dispatch/api_bridge.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/dispatch.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// └── src/cli/provider_init.rs
use anyhow::Result;

use super::server_lifecycle::{prepare_api_daemon, server_is_running, spawn_server};
use super::validate_serverless_context_guard;
use crate::cli::provider_init::ProviderChoice;

/// `jcode api-bridge`: serve the harness API on a Unix socket or stdio.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_api_bridge(
    api_socket: Option<String>,
    stdio: bool,
    cleanup_on_eof: bool,
    require_serverless_context: bool,
    serverless: bool,
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
) -> Result<()> {
    validate_serverless_context_guard(require_serverless_context, serverless)?;
    if stdio || serverless {
        if stdio {
            crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
        }
        // Explicit sockets and SSH tunnels must also fail closed:
        // absence of a remote daemon never permits local inference.
        prepare_api_daemon(
            serverless,
            server_is_running(),
            spawn_server(provider_choice, model, provider_profile),
        )
        .await?;
    }
    if stdio {
        jcode_harness_api_server::run_bridge_stdio_with_cleanup(
            jcode_harness_api_server::legacy_socket_path(),
            cleanup_on_eof,
        )
        .await?;
        return Ok(());
    }
    // The daemon must be up for the bridge to translate onto, and a
    // user running this to try the SDK has usually never started one.
    // Starting it here turns "connection refused, good luck" into a
    // working socket.
    //
    // Local mode is best-effort: a spawn can legitimately fail while a
    // usable daemon exists (another build already holds the runtime
    // dir, say). Aborting then would leave the SDK with no endpoint
    // over a daemon that was fine, so report and listen anyway. If the
    // daemon really is absent, per-client dials fail with a message
    // naming the socket, which is the smaller and more accurate error.
    if !serverless && let Err(error) = spawn_server(provider_choice, model, provider_profile).await
    {
        eprintln!("api-bridge: could not start the jcode server: {error:#}");
        eprintln!("api-bridge: continuing; an already-running server will still be used");
    }
    let api_socket = api_socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(jcode_harness_api_server::api_socket_path);
    // The global `--socket` (and `JCODE_SOCKET`) already selects the
    // daemon socket; `set_socket_path` exported it during startup.
    let legacy_socket = jcode_harness_api_server::legacy_socket_path();
    jcode_harness_api_server::run_bridge(api_socket, legacy_socket).await?;
    Ok(())
}
