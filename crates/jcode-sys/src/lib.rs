// Purpose: Expose platform-specific safe operating system wrappers under the appropriate target flags.
// Invariants: Keep Unix exports separate from Windows and restrict framework bindings to macOS.
// Outbound module/file tree:
// crates/jcode-sys/src/lib.rs
// ├── crates/jcode-sys/src/linux.rs
// ├── crates/jcode-sys/src/macos.rs
// ├── crates/jcode-sys/src/macos_frameworks.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── crates/jcode-sys/src/unix_fs.rs
// ├── crates/jcode-sys/src/unix_io.rs
// └── crates/jcode-sys/src/windows.rs
// Inbound consuming file tree:
// crates/jcode-sys/src/lib.rs
// ├── crates/jcode-app-core/examples/browser_size_probe.rs
// ├── crates/jcode-app-core/examples/search_projection_probe.rs
// ├── crates/jcode-app-core/examples/tool_projection_probe.rs
// ├── crates/jcode-app-core/src/notifications.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-app-core/src/perf/platform.rs
// ├── crates/jcode-app-core/src/server/debug_server_memory_efficiency_tests.rs
// ├── crates/jcode-app-core/src/server/debug_testers.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_start.rs
// ├── crates/jcode-app-core/src/session_window.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/registry_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_session_tests.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/claude_live.rs
// ├── crates/jcode-base/src/cloud_environment/private_files.rs
// ├── crates/jcode-base/src/cloud_environment/tests.rs
// ├── crates/jcode-base/src/inherited_children.rs
// ├── crates/jcode-base/src/mobile_runner_process_tests.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/platform_tests.rs
// ├── crates/jcode-base/src/power_inhibit/windows.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/process_memory/allocator.rs
// ├── crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/session/render/image_context_tests.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/tests/image_preflight_probe.rs
// ├── crates/jcode-base/tests/mobile_http_startup_probe.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-sdk/src/auth/tests/processes.rs
// ├── crates/jcode-sdk/src/launch/teardown.rs
// ├── crates/jcode-sdk/src/launch/tests.rs
// ├── crates/jcode-sdk/src/launch_upgrade.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// ├── crates/jcode-sdk/src/ssh_integration_tests.rs
// ├── crates/jcode-tui/src/tui/app/binary_watch.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_watch.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// ├── crates/jcode-tui/src/tui/app/terminal_liveness.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr.rs
// ├── src/cli/cloud_env/private_transport.rs
// ├── src/cli/cloud_env/tests.rs
// ├── src/cli/cloud_managed/proxy.rs
// ├── src/cli/cloud_move/transport/bounded_output.rs
// ├── src/cli/cloud_session_ops.rs
// ├── src/cli/commands/menubar/helper_process.rs
// ├── src/cli/commands/menubar/macos.rs
// ├── src/cli/commands/menubar/sandbox.rs
// ├── src/cli/ssh_transport/connection.rs
// ├── src/cli/ssh_transport/tests/lifecycle.rs
// ├── src/cli/ssh_transport/tests/reconnect.rs
// └── tests/e2e/test_support/child_process.rs
//! Platform layer for jcode.
//!
//! Every raw OS call that needs `unsafe` belongs in this crate, behind a safe
//! function whose `// SAFETY:` comment explains why callers cannot misuse it.
//! Other crates should depend on these wrappers and deny `unsafe_code`.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(unix)]
mod unix_fs;
#[cfg(unix)]
pub use unix_fs::*;
#[cfg(unix)]
mod unix_io;
#[cfg(unix)]
pub use unix_io::*;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use linux::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "macos")]
pub mod macos_frameworks;
#[cfg(windows)]
pub mod windows;
