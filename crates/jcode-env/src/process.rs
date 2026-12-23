// Purpose: Apply a snapshot of overlay changes to standard and Tokio child commands.
// Invariants: Mask removed keys with env_remove and apply values without mutating the parent. Tokio helpers require the tokio feature.
// Outbound module/file tree:
// crates/jcode-env/src/process.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/process.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser_user_browser_tests.rs
// ├── crates/jcode-app-core/src/tool/computer/osa.rs
// ├── crates/jcode-app-core/src/tool/computer/screen.rs
// ├── crates/jcode-app-core/src/tool/computer/setup.rs
// ├── crates/jcode-app-core/src/tool/computer/sys.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev/process.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-env/src/tests.rs
use super::overlay::overlay_entries;
use std::ffi::OsStr;

/// Apply the overlay to a std command so the child sees jcode's env view.
pub fn apply(cmd: &mut std::process::Command) -> &mut std::process::Command {
    for (key, value) in overlay_entries() {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

/// `std::process::Command::new` with the overlay applied.
pub fn command<S: AsRef<OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    apply(&mut cmd);
    cmd
}

/// Apply the overlay to a tokio command.
#[cfg(feature = "tokio")]
pub fn apply_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for (key, value) in overlay_entries() {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

/// `tokio::process::Command::new` with the overlay applied.
#[cfg(feature = "tokio")]
pub fn tokio_command<S: AsRef<OsStr>>(program: S) -> tokio::process::Command {
    tokio::process::Command::from(command(program))
}
