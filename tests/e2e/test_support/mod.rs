// Purpose: Collect the shared imports and helpers that the end-to-end test modules use.
// Invariants: Unix-only helpers stay gated to Unix. Every helper is re-exported by name.
// Outbound module/file tree:
// tests/e2e/test_support/mod.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── external: tokio-tungstenite [test]
// ├── src/lib.rs
// ├── tests/e2e/mock_provider.rs
// ├── tests/e2e/test_support/child_process.rs
// ├── tests/e2e/test_support/compaction_provider.rs
// ├── tests/e2e/test_support/debug_commands.rs
// ├── tests/e2e/test_support/logs.rs
// ├── tests/e2e/test_support/mod/selfdev_reload.rs
// ├── tests/e2e/test_support/server_client.rs
// ├── tests/e2e/test_support/test_env.rs
// ├── tests/e2e/test_support/transport_scenarios.rs
// └── tests/e2e/test_support/websocket_client.rs
//! End-to-end tests for jcode using a mock provider
//!
//! These tests verify the full flow from user input to response
//! without making actual API calls.

pub(crate) use crate::mock_provider::MockProvider;
pub(crate) use anyhow::{Context, Result};
pub(crate) use async_trait::async_trait;
pub(crate) use futures::{SinkExt, StreamExt, stream};
pub(crate) use jcode::agent::Agent;
pub(crate) use jcode::message::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
pub(crate) use jcode::protocol::{Request, ServerEvent};
pub(crate) use jcode::provider::{EventStream, Provider};
pub(crate) use jcode::server;
pub(crate) use jcode::session::{Session, StoredCompactionState};
pub(crate) use jcode::tool::Registry;
pub(crate) use std::ffi::OsString;
#[cfg(unix)]
pub(crate) use std::io::Read;
pub(crate) use std::net::TcpListener as StdTcpListener;
pub(crate) use std::process::{Child, Command, Stdio};
pub(crate) use std::sync::Arc;
pub(crate) use std::sync::Mutex;
pub(crate) use std::time::{Duration, Instant};
pub(crate) use tokio::net::TcpStream;
pub(crate) use tokio::time::timeout;
pub(crate) use tokio_tungstenite::connect_async;
pub(crate) use tokio_tungstenite::tungstenite::Message as WsMessage;
pub(crate) use tokio_tungstenite::tungstenite::client::IntoClientRequest;

mod child_process;
mod compaction_provider;
mod debug_commands;
mod logs;
#[cfg(unix)]
#[path = "mod/selfdev_reload.rs"]
mod selfdev_reload;
mod server_client;
mod test_env;
mod transport_scenarios;
mod websocket_client;

pub(crate) use child_process::{current_process_cpu_time, kill_child};
#[cfg(unix)]
pub(crate) use child_process::{set_file_mtime, spawn_pty_child};
pub(crate) use compaction_provider::{CapturingCompactionProvider, flatten_text_blocks};
#[cfg(unix)]
pub(crate) use debug_commands::wait_for_default_connected_client_session;
pub(crate) use debug_commands::{
    client_id_map, debug_create_headless_session, debug_create_headless_session_with_command,
    debug_run_command, debug_run_command_json, percentile_ms, wait_for_debug_client_count,
};
pub(crate) use logs::latest_log_excerpt;
#[cfg(unix)]
pub(crate) use selfdev_reload::{
    wait_for_selfdev_client_reload_cycle, wait_for_selfdev_reload_cycle,
};
pub(crate) use server_client::{
    abort_server_and_cleanup, collect_until_done_unix, collect_until_history_unix,
    reserve_tcp_port, subscribe_client, wait_for_server_client, wait_for_server_ready,
    wait_for_socket, wait_for_subscribed_server_client, wait_for_tcp_port,
};
pub(crate) use test_env::{EnvVarGuard, setup_test_env, short_runtime_dir};
pub(crate) use transport_scenarios::{
    run_unix_transport_scenario, run_websocket_transport_scenario, summarize_history_invariant,
};
