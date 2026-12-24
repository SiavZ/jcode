// Purpose: Check environment precedence, shutdown and daemon cleanup on failed launch.
// Invariants: A failed launch must leave the pre-existing registered process alive.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/launch/options.rs
// ├── crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[cfg(unix)]
#[test]
fn swarm_model_reaches_runtime_and_overrides_generic_environment() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let binary = sandbox.path().join("capture-env");
    let captured = sandbox.path().join("swarm-model.txt");
    write_fake_runtime(
        &binary,
        "printf '%s|%s' \"$JCODE_SWARM_MODEL\" \"$JCODE_GLOBAL_HOME\" > \"$CAPTURE_PATH\"\nexit 1",
    );

    let mut options = LaunchOptions {
        jcode_home: Some(sandbox.path().join("instance")),
        inherit_logins: false,
        binary: Some(binary),
        swarm_model: Some("inherit".to_string()),
        startup_timeout: Duration::from_secs(2),
        ..LaunchOptions::default()
    };
    options.env.insert(
        OsString::from("CAPTURE_PATH"),
        captured.as_os_str().to_owned(),
    );
    options.env.insert(
        OsString::from("JCODE_SWARM_MODEL"),
        OsString::from("unwanted-model"),
    );
    options.env.insert(
        OsString::from("JCODE_GLOBAL_HOME"),
        OsString::from("unwanted-home"),
    );

    assert!(
        launch_instance(&options).is_err(),
        "fake runtime should fail startup"
    );
    assert_eq!(
        fs::read_to_string(captured).expect("captured model"),
        format!(
            "inherit|{}",
            std::path::absolute(
                jcode_env::var_os("JCODE_GLOBAL_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(user_jcode_home)
            )
            .unwrap()
            .display()
        )
    );
}

#[cfg(unix)]
#[test]
fn wake_mode_reaches_runtime_and_overrides_generic_environment() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let binary = sandbox.path().join("capture-env");
    let captured = sandbox.path().join("wake-mode.txt");
    write_fake_runtime(
        &binary,
        "printf '%s' \"$JCODE_WAKE_MODE\" > \"$CAPTURE_PATH\"\nexit 1",
    );
    let mut options = LaunchOptions {
        jcode_home: Some(sandbox.path().join("instance")),
        inherit_logins: false,
        binary: Some(binary),
        wake_mode: Some(WakeMode::External),
        startup_timeout: Duration::from_secs(2),
        ..LaunchOptions::default()
    };
    options
        .env
        .insert("CAPTURE_PATH".into(), captured.as_os_str().to_owned());
    options
        .env
        .insert("JCODE_WAKE_MODE".into(), "internal".into());
    assert!(launch_instance(&options).is_err());
    assert_eq!(fs::read_to_string(captured).unwrap(), "external");
}

#[cfg(unix)]
#[test]
fn private_instances_disable_auto_update() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let binary = sandbox.path().join("capture-env");
    let captured = sandbox.path().join("auto-update.txt");
    write_fake_runtime(
        &binary,
        "printf '%s|%s' \"${JCODE_NO_AUTO_UPDATE-unset}\" \"$*\" > \"$CAPTURE_PATH\"\nexit 1",
    );

    let mut options = LaunchOptions {
        jcode_home: Some(sandbox.path().join("instance")),
        inherit_logins: false,
        binary: Some(binary),
        startup_timeout: Duration::from_secs(2),
        ..LaunchOptions::default()
    };
    options.env.insert(
        OsString::from("CAPTURE_PATH"),
        captured.as_os_str().to_owned(),
    );

    assert!(
        launch_instance(&options).is_err(),
        "fake runtime should fail startup"
    );
    assert_eq!(
        fs::read_to_string(captured).expect("captured bridge invocation"),
        format!(
            "1|--no-update api-bridge --api-socket {}",
            sandbox.path().join("instance/run/jcode-api.sock").display()
        )
    );
}

#[test]
fn dropping_an_ephemeral_instance_stops_its_bridge_and_removes_its_home() {
    let home = tempfile::Builder::new()
        .prefix("jcode-sdk-instance-")
        .tempdir()
        .expect("temp home")
        .keep();
    let runtime_dir = home.join("run");
    fs::create_dir(&runtime_dir).expect("runtime dir");
    let child = jcode_env::command("sleep")
        .arg("30")
        .spawn()
        .expect("sleep child");
    let pid = child.id() as i32;
    let instance = LaunchedInstance {
        socket_path: runtime_dir.join("jcode-api.sock"),
        jcode_home: home.clone(),
        runtime_dir,
        child: Mutex::new(Some(child)),
        ephemeral: true,
        cleanup_timeout: Duration::ZERO,
        stopped: AtomicBool::new(false),
    };

    drop(instance);

    assert!(!process_exists(pid), "owned bridge process survived Drop");
    assert!(!home.exists(), "ephemeral instance home survived Drop");
}

/// A daemon owned by the test. Its reaper thread reaps the child as soon as it
/// exits, so a stopped daemon is never left as a zombie that still answers
/// `kill(pid, 0)`. The reaper runs on its own thread because `launch_instance`
/// stops daemons synchronously, before it returns to the test.
struct StandInDaemon {
    pid: i32,
    exited: std::sync::mpsc::Receiver<()>,
}

impl StandInDaemon {
    fn spawn() -> Self {
        let mut child = jcode_env::command("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("stand-in daemon");
        let pid = child.id() as i32;
        let (exited_tx, exited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match child.try_wait() {
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Ok(Some(_)) => break,
                    // Never leak the stand-in, even when nothing stopped it.
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
            let _ = exited_tx.send(());
        });
        Self { pid, exited }
    }

    fn is_running(&self) -> bool {
        matches!(
            self.exited.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        )
    }

    fn wait_for_exit(&self, timeout: Duration) -> bool {
        self.exited.recv_timeout(timeout).is_ok()
    }
}

impl Drop for StandInDaemon {
    fn drop(&mut self) {
        if self.is_running() {
            // The reaper has not reaped the child yet, so this pid still names it.
            let _ = jcode_sys::kill(self.pid, libc::SIGKILL);
        }
    }
}

/// Registers the stand-in daemon for this runtime, as a real bridge's daemon would.
const REGISTER_DAEMON: &str = r#"printf '{"x":{"socket":"%s","pid":%s}}' "$JCODE_RUNTIME_DIR/jcode.sock" "$DAEMON_PID" > "$JCODE_HOME/servers.json""#;

/// Launch a fake `jcode` whose body is `script`; `DAEMON_PID` names `daemon`.
fn launch_with_fake_runtime(
    sandbox: &Path,
    script: &str,
    daemon: &StandInDaemon,
    jcode_home: Option<PathBuf>,
    startup_timeout: Duration,
) -> Result<LaunchedInstance> {
    let binary = sandbox.join("fake-jcode");
    write_fake_runtime(&binary, script);
    let mut options = LaunchOptions {
        jcode_home,
        inherit_logins: false,
        binary: Some(binary),
        startup_timeout,
        ..LaunchOptions::default()
    };
    options.env.insert(
        OsString::from("DAEMON_PID"),
        OsString::from(daemon.pid.to_string()),
    );
    launch_instance(&options)
}

#[test]
fn failed_startup_stops_daemon_when_jcode_exits() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let daemon = StandInDaemon::spawn();
    let error = launch_with_fake_runtime(
        sandbox.path(),
        &format!("{REGISTER_DAEMON}\nexit 1"),
        &daemon,
        None,
        Duration::from_secs(5),
    )
    .err()
    .expect("a runtime that exits should fail startup");
    assert_eq!(error.kind, ErrorKind::StartupFailed);
    assert!(
        daemon.wait_for_exit(Duration::from_secs(2)),
        "daemon registered by the failed runtime survived startup failure"
    );
}

#[test]
fn failed_startup_stops_daemon_when_socket_never_appears() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let daemon = StandInDaemon::spawn();
    let error = launch_with_fake_runtime(
        sandbox.path(),
        &format!("{REGISTER_DAEMON}\nexec sleep 30"),
        &daemon,
        None,
        Duration::from_secs(2),
    )
    .err()
    .expect("a runtime without an API socket should time out");
    assert_eq!(error.kind, ErrorKind::StartupTimeout);
    assert!(
        daemon.wait_for_exit(Duration::from_secs(2)),
        "daemon registered by the timed-out runtime survived startup failure"
    );
}

#[test]
fn failed_startup_leaves_a_daemon_registered_before_the_launch_running() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let home = sandbox.path().join("instance");
    let runtime_dir = home.join("run");
    fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let daemon = StandInDaemon::spawn();
    // A caller-supplied home can already register a daemon from an earlier run.
    let registry = serde_json::json!({
        "x": {
            "socket": runtime_dir.join("jcode.sock").display().to_string(),
            "pid": daemon.pid,
        }
    });
    fs::write(home.join("servers.json"), registry.to_string()).expect("registry");
    let error = launch_with_fake_runtime(
        sandbox.path(),
        "exit 1",
        &daemon,
        Some(home),
        Duration::from_secs(5),
    )
    .err()
    .expect("a runtime that exits should fail startup");
    assert_eq!(error.kind, ErrorKind::StartupFailed);
    assert!(
        daemon.is_running(),
        "failed launch stopped a daemon it did not start"
    );
}

#[cfg(unix)]
#[test]
fn shared_daemon_does_not_inherit_the_foreground_agent_switch() {
    let sandbox = tempfile::tempdir().expect("sandbox");
    let binary = sandbox.path().join("daemon-stub");
    write_fake_runtime(&binary, "env > \"$0.tmp\"\nmv \"$0.tmp\" \"$0.env\"");
    let _switch = jcode_env::EnvVarGuard::set("CLAUDE_CODE_FORK_SUBAGENT", "0");
    let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", sandbox.path().join("jcode.sock"));

    let options = LaunchOptions {
        api_socket: Some(sandbox.path().join("jcode-api.sock")),
        binary: Some(binary.clone()),
        start_timeout: Duration::from_millis(100),
        ..LaunchOptions::default()
    };
    assert!(ensure_runtime(&options, &|_| {}).is_err());

    let captured = binary.with_extension("env");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !captured.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let seen = std::fs::read_to_string(captured).expect("stub environment");
    assert!(seen.contains("PATH="), "{seen}");
    assert!(!seen.contains("CLAUDE_CODE_FORK_SUBAGENT"));
}
