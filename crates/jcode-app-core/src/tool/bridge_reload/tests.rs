// Purpose: Check bridge command-line parsing, newest desktop build selection, and on Linux live bridge replacement with rollback.
// Invariants: A failed replacement bridge is reported as failed and the previous bridge is restored on the same socket.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bridge_reload/tests.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn cmdline_prefers_resolved_exe_and_strips_deleted_suffix() {
    let raw = b"jcode\0api-bridge\0--api-socket\0/tmp/a.sock\0";
    let launch = parse_cmdline(raw, Some(PathBuf::from("/opt/jcode (deleted)"))).unwrap();
    assert_eq!(launch.program, PathBuf::from("/opt/jcode"));
    assert_eq!(launch.args, ["api-bridge", "--api-socket", "/tmp/a.sock"]);
}

#[test]
fn cmdline_falls_back_to_argv0() {
    let launch = parse_cmdline(b"/bin/bridge\0", None).unwrap();
    assert_eq!(launch.program, PathBuf::from("/bin/bridge"));
    assert!(launch.args.is_empty());
    assert!(parse_cmdline(b"", None).is_none());
}

#[test]
fn desktop_launch_picks_newest_profile_build() {
    let root = tempfile::tempdir().unwrap();
    for profile in ["debug", "release"] {
        let dir = root.path().join("target").join(profile);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("jcode-harness-api-bridge"), b"").unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    let launch = desktop_bridge_launch(root.path()).unwrap();
    assert!(
        launch
            .program
            .ends_with("target/release/jcode-harness-api-bridge")
    );
    assert!(launch.args.is_empty());
}

/// End-to-end against real processes: a fake bridge on a private socket is
/// replaced by a new one, and a broken new binary rolls back to the old.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn restart_replaces_bridge_and_rolls_back_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("api.sock");
    let script = dir.path().join("bridge.py");
    std::fs::write(
        &script,
        "import socket,sys,os\n\
         p=sys.argv[1]\n\
         if '--help' in sys.argv: sys.exit(0)\n\
         if 'broken' in sys.argv: sys.exit(3)\n\
         try: os.unlink(p)\n\
         except OSError: pass\n\
         s=socket.socket(socket.AF_UNIX); s.bind(p); s.listen(8)\n\
         while True: s.accept()[0].close()\n",
    )
    .unwrap();
    let log = dir.path().join("log");
    let python = |args: &[&str]| BridgeLaunch {
        program: PathBuf::from("python3"),
        args: [script.display().to_string(), socket.display().to_string()]
            .into_iter()
            .chain(args.iter().map(|arg| arg.to_string()))
            .collect(),
    };

    let first = spawn_bridge(&python(&[]), &log).unwrap().pid;
    assert!(wait_for_socket(&socket, BRIDGE_START_TIMEOUT, None).await);
    assert_eq!(listener_pid(&socket).unwrap(), Some(first as i32));

    let result = restart_bridge(
        python(&[]),
        socket.clone(),
        log.clone(),
        dir.path().join("out1"),
    )
    .await
    .unwrap();
    assert_eq!(
        result.status,
        Some(crate::bus::BackgroundTaskStatus::Completed)
    );
    let second = listener_pid(&socket).unwrap().unwrap();
    assert_ne!(second, first as i32);
    assert!(!process_alive(first as i32));

    // `--help` succeeds, so preflight passes, but the bridge exits at once.
    let result = restart_bridge(
        python(&["broken"]),
        socket.clone(),
        log.clone(),
        dir.path().join("out2"),
    )
    .await
    .unwrap();
    assert_eq!(
        result.status,
        Some(crate::bus::BackgroundTaskStatus::Failed)
    );
    let progress = std::fs::read_to_string(dir.path().join("out2")).unwrap();
    assert!(progress.contains("exited before accepting"), "{progress}");
    assert!(progress.contains("rolled back"), "{progress}");
    let restored = listener_pid(&socket).unwrap().unwrap();
    assert_ne!(restored, second);
    stop_process(restored).await.unwrap();
}
