// Purpose: Load the SSH transport tests and hold their shared helpers.
// Invariants: No test opens a real SSH connection.
// Outbound module/file tree:
// src/cli/ssh_transport/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/cli/ssh_transport.rs
// ├── src/cli/ssh_transport/accept.rs
// ├── src/cli/ssh_transport/backoff.rs
// ├── src/cli/ssh_transport/connection.rs
// ├── src/cli/ssh_transport/handshake.rs
// ├── src/cli/ssh_transport/options.rs
// ├── src/cli/ssh_transport/stdio_bridge.rs
// ├── src/cli/ssh_transport/tests/bridge.rs
// ├── src/cli/ssh_transport/tests/lifecycle.rs
// ├── src/cli/ssh_transport/tests/reconnect.rs
// └── src/cli/ssh_transport/tests/ssh_command.rs
use super::accept::accept_connections;
use super::backoff::ReconnectBackoff;
use super::connection::SshConnection;
use super::handshake::{
    HANDSHAKE_LIMIT, NativeHandshake, PROTOCOL, read_handshake, verify_daemon_protocol,
};
use super::options::{SshOptions, configure_transport};
use super::stdio_bridge::bridge_stream;
use super::{NativeSsh, RECONNECT_BACKOFF_MAX, STARTUP_TIMEOUT, STDERR_LIMIT, private_directory};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::sync::watch;

mod bridge;
mod lifecycle;
mod reconnect;
mod ssh_command;

fn hello() -> String {
    serde_json::to_string(&NativeHandshake {
        kind: "jcode-native-stdio".into(),
        protocol: PROTOCOL,
        version: "test-build".into(),
        working_dir: "/remote/home".into(),
        socket_path: "/remote/native.sock".into(),
    })
    .unwrap()
        + "\n"
}

fn shell(script: &str) -> Command {
    let mut command = jcode_env::tokio_command("/bin/sh");
    command.arg("-c").arg(script);
    command
}
