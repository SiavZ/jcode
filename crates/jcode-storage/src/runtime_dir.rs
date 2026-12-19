// Purpose: Resolve the platform runtime directory for sockets and ephemeral state.
// Invariants: Honor the runtime override first and create the temp fallback owner-only per OS user.
// Outbound module/file tree:
// crates/jcode-storage/src/runtime_dir.rs
// ├── crates/jcode-core/src/fs.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/unix.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-storage/src/runtime_dir.rs
// └── crates/jcode-storage/src/lib.rs
use std::path::{Path, PathBuf};

/// Platform-aware runtime directory for sockets and ephemeral state.
///
/// - Linux: `$XDG_RUNTIME_DIR` (typically `/run/user/<uid>`)
/// - macOS: `$TMPDIR` (per-user, e.g. `/var/folders/xx/.../T/`)
/// - Fallback: `std::env::temp_dir()`
///
/// Can be overridden with `$JCODE_RUNTIME_DIR`.
pub fn runtime_dir() -> PathBuf {
    if let Ok(dir) = jcode_env::var("JCODE_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(dir) = jcode_env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(dir) = jcode_env::var("TMPDIR") {
            return PathBuf::from(dir);
        }
    }

    let dir = fallback_runtime_dir();
    ensure_private_runtime_dir(&dir);
    dir
}

fn fallback_runtime_dir() -> PathBuf {
    std::env::temp_dir().join(format!("jcode-{}", runtime_user_discriminator()))
}

#[cfg(unix)]
fn runtime_user_discriminator() -> String {
    jcode_sys::geteuid().to_string()
}

#[cfg(not(unix))]
fn runtime_user_discriminator() -> String {
    let raw = jcode_env::var("USERNAME")
        .or_else(|_| jcode_env::var("USER"))
        .unwrap_or_else(|_| "user".to_string());
    let sanitized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "user".to_string()
    } else {
        sanitized
    }
}

pub(crate) fn ensure_private_runtime_dir(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(unix)]
    {
        let _ = jcode_core::fs::set_directory_permissions_owner_only(path);
    }
}
