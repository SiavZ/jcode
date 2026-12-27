// Purpose: Prove a real daemon goes on serving when the build it reloads into cannot be started.
// Invariants: The daemon, its exec and its sockets are real. Its home, runtime and install folders are temporary.
// Outbound module/file tree:
// tests/e2e/binary_integration/reload_fallback.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── tests/e2e/test_support/mod.rs
use crate::test_support::*;
use std::os::unix::fs::PermissionsExt;

/// The old daemon had stopped its sessions and removed its sockets by then, so
/// it exited and nothing served its clients or the turns it had cut.
#[tokio::test]
async fn a_reload_into_a_build_that_cannot_start_keeps_the_daemon() -> Result<()> {
    let _env = setup_test_env()?;
    let mut wrong = Vec::new();
    for (case, build, mode, in_place) in [
        // An install that was cut off.
        ("not executable", "half a build", 0o644, false),
        // As when a library is missing or the system refuses the signature.
        ("dies at once", "#!/bin/sh\nexit 1\n", 0o755, false),
        // The daemon's own file was replaced, so no build is left to run.
        ("own file replaced", "#!/bin/sh\nexit 1\n", 0o755, true),
    ] {
        if let Err(error) = reload_into(build, mode, in_place).await {
            wrong.push(format!("{case}: {error:#}"));
        }
    }
    assert_eq!(wrong, [""; 0]);
    Ok(())
}

async fn reload_into(build: &str, mode: u32, in_place: bool) -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("jcode-reload-fallback-")
        .tempdir()?;
    let [runtime, home, install] = ["runtime", "home", "install"].map(|d| root.path().join(d));
    for dir in [&runtime, &home, &install] {
        std::fs::create_dir_all(dir)?;
    }
    let (socket, debug) = (runtime.join("jcode.sock"), runtime.join("jcode-debug.sock"));
    let own = root.path().join("jcode");
    std::fs::copy(env!("CARGO_BIN_EXE_jcode"), &own)?;
    let mut child = jcode_env::command(&own)
        .args(["--no-update", "--socket"])
        .arg(&socket)
        .arg("serve")
        // The in-process shortcut of other tests would skip the exec.
        .env_remove("JCODE_TEST_SESSION")
        .env("JCODE_HOME", &home)
        .env("JCODE_RUNTIME_DIR", &runtime)
        .env("JCODE_INSTALL_DIR", &install)
        .env("JCODE_DEBUG_CONTROL", "1")
        .env("JCODE_TEMP_SERVER", "1")
        .env("JCODE_SERVER_OWNER_PID", std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    let result = async {
        wait_for_server_ready(&socket, &debug).await?;
        // Newer than the running build, so a reload picks it.
        let stable = home.join("builds/stable/jcode");
        let target = if in_place { &own } else { &stable };
        std::fs::create_dir_all(target.parent().unwrap())?;
        let new = root.path().join("new-build");
        std::fs::write(&new, build)?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode))?;
        std::fs::rename(&new, target)?;

        let mut client = wait_for_server_client(&socket).await?;
        client.subscribe().await?;
        client.reload().await?;
        // The client hears that no reload comes, and is never told to wait for
        // one: it would hold its prompts for a restart.
        let told = async {
            loop {
                match client.read_event().await? {
                    ServerEvent::Reloading { .. } => anyhow::bail!("told to wait"),
                    ServerEvent::ReloadProgress { success, .. } => {
                        anyhow::ensure!(success == Some(false), "told of a success");
                        return Ok(());
                    }
                    _ => {}
                }
            }
        };
        match tokio::time::timeout(Duration::from_secs(120), told).await {
            Ok(told) => told?,
            Err(_) => anyhow::bail!("the client is not told"),
        }
        let report = jcode_env::command(env!("CARGO_BIN_EXE_jcode"))
            .args(["--no-update", "--socket"])
            .arg(&socket)
            .args(["server", "reload", "--force"])
            .env("JCODE_HOME", &home)
            .env("JCODE_RUNTIME_DIR", &runtime)
            .output()?;
        let said = String::from_utf8_lossy(&report.stderr).into_owned();
        anyhow::ensure!(
            !report.status.success() && said.contains("cannot be started"),
            "`jcode server reload` said: {} {said}",
            String::from_utf8_lossy(&report.stdout)
        );
        anyhow::ensure!(child.try_wait()?.is_none(), "the daemon is gone");
        wait_for_server_client(&socket).await?;
        Ok(())
    }
    .await;
    kill_child(&mut child);
    result
}
