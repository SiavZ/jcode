// Purpose: Check reload handoff, spawn locks, resume failures and server readiness.
// Invariants: ReloadTestEnv gives each test its own socket and restores the environment.
// Outbound module/file tree:
// src/cli/dispatch/tests/server_lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── src/cli/args.rs
// └── src/cli/dispatch_tests.rs
use super::*;
use crate::transport::Listener;

struct ReloadTestEnv {
    prev_socket: Option<std::ffi::OsString>,
    prev_runtime: Option<std::ffi::OsString>,
    socket_path: std::path::PathBuf,
}

impl ReloadTestEnv {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let socket_path = temp.path().join("jcode.sock");
        let prev_socket = jcode_env::var_os("JCODE_SOCKET");
        let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
        crate::server::set_socket_path(socket_path.to_str().expect("utf8 socket path"));
        crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());
        // Keep tempdir alive for the duration of the test helper.
        let _ = temp.keep();
        Self {
            prev_socket,
            prev_runtime,
            socket_path,
        }
    }
}

impl Drop for ReloadTestEnv {
    fn drop(&mut self) {
        crate::server::clear_reload_marker();
        let _ = std::fs::remove_file(&self.socket_path);
        if let Some(prev_socket) = &self.prev_socket {
            crate::env::set_var("JCODE_SOCKET", prev_socket);
        } else {
            crate::env::remove_var("JCODE_SOCKET");
        }
        if let Some(prev_runtime) = &self.prev_runtime {
            crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
    }
}

#[test]
fn per_run_replacement_keeps_ownership_after_local_fallback() {
    let _guard = crate::storage::lock_test_env();
    let _owner = jcode_env::EnvVarGuard::capture("JCODE_PER_RUN_SERVER_OWNER_PID");
    let _socket = jcode_env::EnvVarGuard::capture("JCODE_SOCKET");
    let _runtime = jcode_env::EnvVarGuard::remove("JCODE_SERVERLESS_RUNTIME");
    let temp = tempfile::tempdir().unwrap();
    let _runtime_dir = jcode_env::EnvVarGuard::set("JCODE_RUNTIME_DIR", temp.path());
    let private = server::use_per_run_socket();
    let replacement = ServerLifetime::Shared.on_socket(&server::socket_path());
    assert_eq!(replacement, ServerLifetime::OwnedBy(std::process::id()));
    assert_eq!(
        ServerLifetime::OwnedBy(123).on_socket(&server::socket_path()),
        replacement
    );
    assert_eq!(
        serve_subcommand_args(replacement)[3],
        std::process::id().to_string()
    );
    // Neither an inherited owner nor a matching basename in another directory
    // may change the lifetime of an ordinary custom or shared daemon.
    for socket in [
        server::default_socket_path(),
        temp.path().join("custom.sock"),
        temp.path()
            .join(std::path::Path::new(&private).file_name().unwrap()),
    ] {
        assert_eq!(
            ServerLifetime::Shared.on_socket(&socket),
            ServerLifetime::Shared
        );
        assert_eq!(
            ServerLifetime::OwnedBy(123).on_socket(&socket),
            ServerLifetime::OwnedBy(123)
        );
    }
}

/// The shared daemon must keep its plain `serve` argv; an owned server must
/// ask for the temporary lifecycle and name its owner, or the ephemeral server
/// a headless `run` starts would outlive the run (#1748).
#[test]
fn owned_server_argv_requests_the_temporary_lifecycle() {
    assert_eq!(
        serve_subcommand_args(ServerLifetime::Shared),
        vec!["serve".to_string()]
    );
    assert_eq!(
        serve_subcommand_args(ServerLifetime::OwnedBy(4321)),
        vec![
            "serve".to_string(),
            "--temporary-server".to_string(),
            "--owner-pid".to_string(),
            "4321".to_string(),
        ]
    );

    // The argv must parse back into the flags `serve` actually reads.
    let argv = std::iter::once("jcode".to_string())
        .chain(serve_subcommand_args(ServerLifetime::OwnedBy(4321)))
        .collect::<Vec<_>>();
    // parse_args already runs clap on a large stack.
    let parsed = crate::cli::args::parse_args(argv).expect("parse owned serve argv");
    assert!(matches!(
        parsed.command,
        Some(Command::Serve {
            temporary_server: true,
            owner_pid: Some(4321),
            ..
        })
    ));
}

#[cfg(unix)]
#[test]
fn spawn_lock_serializes_shared_server_bootstrap() {
    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("jcode.sock");
    let lock_path = spawn_lock_path(&socket_path);

    let first = try_acquire_spawn_lock(&lock_path)
        .expect("acquire first lock")
        .expect("first lock should succeed");
    let second = try_acquire_spawn_lock(&lock_path).expect("acquire second lock");
    assert!(
        second.is_none(),
        "second lock should be held by first guard"
    );

    drop(first);

    let third = try_acquire_spawn_lock(&lock_path)
        .expect("acquire third lock")
        .expect("third lock should succeed after release");
    drop(third);

    assert!(
        !lock_path.exists(),
        "lock file should be cleaned up when the guard drops"
    );
}

/// A wedged daemon kept its lock while its full accept backlog refused every
/// connect, and each spawn attempt left one more `serve` child behind.
#[cfg(unix)]
#[tokio::test]
async fn spawn_server_waits_on_a_held_daemon_lock_instead_of_spawning() {
    use super::super::server_lifecycle::spawn_server_with_executable;
    use std::os::unix::fs::PermissionsExt;

    let _guard = crate::storage::lock_test_env();
    let env = ReloadTestEnv::new();
    let dir = env.socket_path.parent().unwrap().to_path_buf();
    // A socket path nothing can connect to.
    std::fs::write(&env.socket_path, b"").unwrap();

    let spawned = dir.join("serve-was-spawned");
    let fake_server = dir.join("fake-jcode");
    std::fs::write(
        &fake_server,
        format!("#!/bin/sh\n: > '{}'\n", spawned.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake_server, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spawn = || {
        spawn_server_with_executable(&ProviderChoice::Auto, None, None, Some(fake_server.clone()))
    };

    // ReloadTestEnv dials the shared socket, whose lock is runtime-dir scoped.
    let lock_path = dir.join("jcode-daemon.lock");
    let lock = std::fs::File::create(&lock_path).unwrap();
    jcode_sys::flock(&lock, libc::LOCK_EX | libc::LOCK_NB).unwrap();
    assert!(server::daemon_lock_is_held(&env.socket_path));
    let isolated = dir.join("isolated.sock");
    assert!(!server::daemon_lock_is_held(&isolated));

    let error = spawn()
        .await
        .expect_err("an unreachable lock holder is not a ready server");
    assert!(
        !spawned.exists(),
        "spawned a second server while the daemon lock was held: {error:#}"
    );
    assert!(lock_path.exists(), "a lock in use must not be unlinked");

    // A stale socket with a free lock still gets its replacement server, and
    // an isolated server's own lock does not stand in its way.
    drop(lock);
    let isolated_lock = std::fs::File::create(dir.join("isolated.sock.daemon.lock")).unwrap();
    jcode_sys::flock(&isolated_lock, libc::LOCK_EX | libc::LOCK_NB).unwrap();
    assert!(server::daemon_lock_is_held(&isolated));
    assert!(!server::daemon_lock_is_held(&env.socket_path));
    let _ = spawn().await;
    assert!(
        spawned.exists(),
        "a free daemon lock must not block a spawn"
    );
}

#[test]
fn resolve_resume_id_imports_raw_codex_session_ids() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());

    let codex_dir = temp.path().join("external/.codex/sessions/2026/04/16");
    std::fs::create_dir_all(&codex_dir).expect("create codex dir");
    std::fs::write(
            codex_dir.join("rollout.jsonl"),
            concat!(
                "{\"timestamp\":\"2026-04-16T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-cli-resume-test\",\"timestamp\":\"2026-04-16T09:59:00Z\",\"cwd\":\"/tmp/codex-cli-resume\"}}\n",
                "{\"timestamp\":\"2026-04-16T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Resume this Codex session\"}]}}\n",
                "{\"timestamp\":\"2026-04-16T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Imported\"}]}}\n"
            ),
        )
        .expect("write codex transcript");

    let resolved = resolve_resume_id("codex-cli-resume-test").expect("resolve codex id");
    let imported_id = crate::import::imported_codex_session_id("codex-cli-resume-test");
    assert_eq!(resolved, imported_id);

    let session = crate::session::Session::load(&resolved).expect("load imported session");
    assert_eq!(session.messages.len(), 2);

    crate::env::remove_var("JCODE_HOME");
}

#[test]
fn resume_failure_defers_to_server_during_reload_handoff() {
    // Issue #328: when `--resume <id>` cannot be resolved locally but a reload/
    // update/restart handoff is in progress (JCODE_RESUMING set), we must defer
    // to the server instead of exiting with "No session found matching ...".
    let with_resuming = |key: &str| {
        if key == "JCODE_RESUMING" {
            Some(std::ffi::OsString::from("1"))
        } else {
            None
        }
    };
    assert_eq!(
        resume_resolution_failure_action("ses_1780655839703_174710856", with_resuming),
        ResumeResolutionFailureAction::DeferToServer,
    );
}

#[test]
fn resume_failure_exits_when_no_handoff_in_progress() {
    // Without a reload handoff, an unresolved id is a genuine user error and
    // should still surface the actionable "use --resume to list" message + exit.
    let no_env = |_key: &str| Option::<std::ffi::OsString>::None;
    assert_eq!(
        resume_resolution_failure_action("totally-bogus-id", no_env),
        ResumeResolutionFailureAction::Exit,
    );
}

#[tokio::test]
async fn wait_for_existing_reload_server_uses_reloading_server_instead_of_spawning() {
    let _guard = crate::storage::lock_test_env();
    let env = ReloadTestEnv::new();
    crate::server::write_reload_state(
        "reload-test",
        "hash",
        crate::server::ReloadPhase::Starting,
        None,
    );

    let bind_path = env.socket_path.clone();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let bind_task = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let listener = Listener::bind(&bind_path).expect("bind replacement listener");
        crate::server::write_reload_state(
            "reload-test",
            "hash",
            crate::server::ReloadPhase::SocketReady,
            None,
        );
        let _listener = listener;
        let _ = release_rx.await;
    });

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        wait_for_existing_reload_server("test"),
    )
    .await
    .expect("reload wait should not hang");
    let _ = release_tx.send(());
    bind_task.await.expect("bind task");
    assert!(result);
}

#[tokio::test]
async fn wait_for_existing_reload_server_returns_false_for_failed_reload() {
    let _guard = crate::storage::lock_test_env();
    let _env = ReloadTestEnv::new();
    crate::server::write_reload_state(
        "reload-test",
        "hash",
        crate::server::ReloadPhase::Failed,
        Some("boom".to_string()),
    );

    assert!(!wait_for_existing_reload_server("test").await);
}

#[tokio::test]
async fn wait_for_resuming_server_detects_delayed_listener_without_marker() {
    let _guard = crate::storage::lock_test_env();
    let env = ReloadTestEnv::new();

    let bind_path = env.socket_path.clone();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let bind_task = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let listener = Listener::bind(&bind_path).expect("bind delayed listener");
        let _listener = listener;
        let _ = release_rx.await;
    });

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        wait_for_resuming_server("test", std::time::Duration::from_secs(1)),
    )
    .await
    .expect("resume wait should not hang");
    let _ = release_tx.send(());
    bind_task.await.expect("bind task");
    assert!(
        result,
        "resume wait should detect a delayed server without requiring a reload marker"
    );
}

#[tokio::test]
async fn wait_for_reloading_server_returns_false_when_idle() {
    let _guard = crate::storage::lock_test_env();
    let _env = ReloadTestEnv::new();

    assert!(!wait_for_reloading_server().await);
}

#[tokio::test]
async fn wait_for_reloading_server_returns_false_when_reload_failed() {
    let _guard = crate::storage::lock_test_env();
    let _env = ReloadTestEnv::new();
    crate::server::write_reload_state(
        "reload-test",
        "hash",
        crate::server::ReloadPhase::Failed,
        Some("boom".to_string()),
    );

    assert!(!wait_for_reloading_server().await);
}

#[tokio::test]
async fn wait_for_reloading_server_returns_true_for_live_listener() {
    let _guard = crate::storage::lock_test_env();
    let env = ReloadTestEnv::new();
    let _listener = Listener::bind(&env.socket_path).expect("bind listener");

    assert!(wait_for_reloading_server().await);
}

#[tokio::test]
async fn server_is_running_at_treats_live_listener_as_running_without_pong() {
    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("jcode.sock");

    let _listener = Listener::bind(&socket_path).expect("bind listener");

    assert!(
        server_is_running_at(&socket_path).await,
        "a live listener should prevent duplicate server spawns even if ping is slow or absent"
    );
}

/// Claude Code's Bash carries the foreground-agent switch, so a daemon an agent
/// starts must not hand it on to every session it hosts.
#[cfg(unix)]
#[tokio::test]
async fn spawned_daemon_does_not_inherit_the_foreground_agent_switch() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = crate::storage::lock_test_env();
    let env = ReloadTestEnv::new();
    let _switch = jcode_env::EnvVarGuard::set("CLAUDE_CODE_FORK_SUBAGENT", "0");
    let _control = jcode_env::EnvVarGuard::set("JCODE_TEST_INHERITED", "yes");
    let stub = env.socket_path.with_file_name("daemon-stub");
    std::fs::write(&stub, "#!/bin/sh\nenv > \"$0.env\"\nexit 1\n").expect("write stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).expect("chmod stub");

    super::server_lifecycle::spawn_server_with_executable(
        &ProviderChoice::Auto,
        None,
        None,
        Some(stub.clone()),
    )
    .await
    .expect_err("the stub never becomes a server");

    let seen = std::fs::read_to_string(stub.with_extension("env")).expect("stub environment");
    assert!(seen.contains("JCODE_TEST_INHERITED=yes"), "{seen}");
    assert!(!seen.contains("CLAUDE_CODE_FORK_SUBAGENT"));
}
