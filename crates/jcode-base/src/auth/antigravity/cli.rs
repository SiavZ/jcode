// Purpose: Find an executable agy and delegate interactive ACP login to it.
// Invariants: Respect the explicit executable override and reject browserless login before launching the process.
// Outbound module/file tree:
// crates/jcode-base/src/auth/antigravity/cli.rs
// ├── crates/jcode-base/src/auth/commands.rs
// ├── external: agy [runtime]
// ├── external: anyhow [runtime]
// ├── external: jcode_env [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/antigravity/cli.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// └── crates/jcode-base/src/auth/antigravity/tests.rs
/// Resolve the official Antigravity CLI without inspecting OAuth credentials.
/// An explicit override is authoritative, including when it is invalid.
pub fn official_cli_path() -> Option<std::path::PathBuf> {
    if let Some(path) = jcode_env::var_os("JCODE_ANTIGRAVITY_CLI") {
        let path = std::path::PathBuf::from(path);
        return executable_file(&path).then_some(path);
    }
    jcode_env::var_os("PATH").and_then(|paths| {
        let candidates = crate::auth::commands::command_candidates("agy");
        std::env::split_paths(&paths)
            .flat_map(|dir| candidates.iter().map(move |name| dir.join(name)))
            .find(|path| executable_file(path))
    })
}

fn executable_file(path: &std::path::Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn official_cli_available() -> bool {
    official_cli_path().is_some()
}

/// Let the official CLI own its interactive authentication and token storage.
pub async fn login_official_cli(no_browser: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        !no_browser,
        "Antigravity ACP does not support jcode --no-browser. Run `agy acp --login` directly using the official CLI's supported login options."
    );
    let executable = official_cli_path().ok_or_else(|| anyhow::anyhow!("Official Antigravity CLI not found. Install `agy` or set JCODE_ANTIGRAVITY_CLI, then run `agy acp --login`."))?;
    let status = jcode_env::tokio_command(executable)
        .args(["acp", "--login"])
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .await?;
    anyhow::ensure!(
        status.success(),
        "Official Antigravity login failed ({status}). Run `agy acp --login` directly for diagnostics."
    );
    Ok(())
}
