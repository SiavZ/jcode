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
    for (case, build, mode) in [
        // An install that was cut off.
        ("not executable", "half a build", 0o644),
        // As when a library is missing or the system refuses the signature.
        ("dies at once", "#!/bin/sh\nexit 1\n", 0o755),
    ] {
        if let Err(error) = reload_into(build, mode).await {
            wrong.push(format!("{case}: {error:#}"));
        }
    }
    assert_eq!(wrong, [""; 0]);
    Ok(())
}

async fn reload_into(build: &str, mode: u32) -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("jcode-reload-fallback-")
        .tempdir()?;
    let [runtime, home, install] = ["runtime", "home", "install"].map(|d| root.path().join(d));
    for dir in [&runtime, &home, &install] {
        std::fs::create_dir_all(dir)?;
    }
    let (socket, debug) = (runtime.join("jcode.sock"), runtime.join("jcode-debug.sock"));
    let mut child = jcode_env::command(env!("CARGO_BIN_EXE_jcode"))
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
        std::fs::create_dir_all(stable.parent().unwrap())?;
        std::fs::write(&stable, build)?;
        std::fs::set_permissions(&stable, std::fs::Permissions::from_mode(mode))?;

        let mut client = wait_for_server_client(&socket).await?;
        client.subscribe().await?;
        client.reload().await?;
        let gone = async { while client.read_event().await.is_ok() {} };
        tokio::time::timeout(Duration::from_secs(120), gone).await?;
        for _ in 0..1200 {
            if let Some(status) = child.try_wait()? {
                anyhow::bail!("the daemon is gone: {status}");
            }
            // Only a daemon that came up through a reload writes this.
            let marker = std::fs::read_to_string(runtime.join("jcode.reload"));
            if marker.is_ok_and(|marker| marker.contains("socket_ready")) {
                wait_for_server_client(&socket).await?;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        anyhow::bail!("the daemon runs but did not reload")
    }
    .await;
    kill_child(&mut child);
    result
}
