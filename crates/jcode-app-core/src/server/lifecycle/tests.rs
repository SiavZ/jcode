// Purpose: Exercise private socket ownership, reexec arguments and shutdown admission with pending work.
// Invariants: Reject mismatched metadata and keep per-run servers alive while clients, workers or claimed deliveries remain.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

struct EnvGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    entries: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl EnvGuard {
    fn capture(names: &[&'static str]) -> Self {
        // Shared process-wide lock: env vars are global, so a private
        // mutex here would race every other env-mutating test (issue #593).
        let _lock = crate::storage::lock_test_env();
        let entries = names
            .iter()
            .map(|name| (*name, jcode_env::var_os(name)))
            .collect();
        Self { _lock, entries }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (name, value) in &self.entries {
            if let Some(value) = value {
                crate::env::set_var(name, value);
            } else {
                crate::env::remove_var(name);
            }
        }
    }
}

#[test]
fn local_resume_socket_requires_both_the_owner_and_a_fresh_nonce() {
    let _guard = EnvGuard::capture(&[RUN_OWNER_ENV, "JCODE_SOCKET"]);
    let owner = std::process::id();
    let hosted = use_per_run_socket();
    use_local_resume_socket();
    let local = super::super::socket_path();
    assert_ne!(local, Path::new(&hosted));
    assert_eq!(per_run_server_owner(&local), Some(owner));
    assert!(!matches_run_owner(&local, owner + 1));
    assert!(!matches_run_owner(
        Path::new("/tmp/jcode-local-42-shared.sock"),
        42
    ));
    use_local_resume_socket();
    assert_ne!(local, super::super::socket_path());
}

#[test]
fn temporary_policy_requires_explicit_marker() {
    let _guard = EnvGuard::capture(&[TEMP_SERVER_ENV, SERVER_SCOPE_ENV, OWNER_PID_ENV]);
    crate::env::remove_var(TEMP_SERVER_ENV);
    crate::env::remove_var(SERVER_SCOPE_ENV);
    crate::env::set_var(OWNER_PID_ENV, "123");

    assert_eq!(temporary_server_policy_from_env(), None);
}

#[test]
fn temporary_policy_reads_owner_and_timeout() {
    let _guard = EnvGuard::capture(&[
        TEMP_SERVER_ENV,
        SERVER_SCOPE_ENV,
        OWNER_PID_ENV,
        TEMP_IDLE_SECS_ENV,
    ]);
    crate::env::set_var(SERVER_SCOPE_ENV, "temporary");
    crate::env::set_var(OWNER_PID_ENV, "123");
    crate::env::set_var(TEMP_IDLE_SECS_ENV, "42");

    assert_eq!(
        temporary_server_policy_from_env(),
        Some(TemporaryServerPolicy {
            owner_pid: Some(123),
            idle_timeout_secs: 42,
        })
    );
}

#[test]
fn temporary_metadata_path_is_socket_scoped() {
    assert_eq!(
        metadata_path(Path::new("/tmp/example/jcode.sock")),
        PathBuf::from("/tmp/example/jcode.sock.server.json")
    );
}

#[test]
fn per_run_secondary_client_needs_matching_temporary_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let file = tempfile::NamedTempFile::new_in(temp.path()).unwrap();
    let socket = PathBuf::from(per_run_socket(4321));
    let mut meta = TemporaryServerMetadata {
        schema_version: 1,
        scope: "temporary".into(),
        pid: 9876,
        ppid: Some(4321),
        owner_pid: Some(4321),
        started_at: chrono::Utc::now().to_rfc3339(),
        socket_path: socket.display().to_string(),
        debug_socket_path: String::new(),
        idle_timeout_secs: 42,
        argv: vec!["jcode".into(), "serve".into()],
    };
    let recorded = |path: &Path, meta: &TemporaryServerMetadata| {
        std::fs::write(file.path(), serde_json::to_vec(meta).unwrap()).unwrap();
        read_run_policy(path, file.path())
            .unwrap()
            .and_then(|policy| policy.owner_pid)
    };
    assert_eq!(recorded(&socket, &meta), Some(4321));
    let mut marker = crate::server::ReloadState {
        request_id: "packaged_upgrade_test".into(),
        hash: "packaged".into(),
        pid: std::process::id(),
        phase: crate::server::ReloadPhase::Starting,
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    };
    let legacy = |state: &crate::server::ReloadState| {
        legacy_exec_policy(&socket, file.path(), false, Some(state))
    };
    assert_eq!(
        legacy(&marker),
        Some(TemporaryServerPolicy {
            owner_pid: Some(4321),
            idle_timeout_secs: 42
        })
    );
    marker.pid = 0;
    assert_eq!(legacy(&marker), None);
    // Another daemon won the shared marker race. The exec hint survives
    // and the socket sidecar still identifies the original client.
    assert_eq!(
        legacy_exec_policy(&socket, file.path(), true, Some(&marker))
            .unwrap()
            .owner_pid,
        Some(4321)
    );
    assert_eq!(legacy_exec_policy(&socket, file.path(), false, None), None);
    assert_eq!(
        legacy_exec_policy(Path::new("/tmp/custom.sock"), file.path(), true, None),
        None
    );
    marker.pid = std::process::id();
    marker.phase = crate::server::ReloadPhase::SocketReady;
    assert_eq!(legacy(&marker), None);
    marker.phase = crate::server::ReloadPhase::Starting;
    marker.timestamp = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
    assert_eq!(legacy(&marker), None);
    assert_eq!(recorded(Path::new(&per_run_socket(9876)), &meta), None);
    meta.scope = "shared".into();
    assert_eq!(recorded(&socket, &meta), None);
    meta.scope = "temporary".into();
    meta.owner_pid = Some(5555);
    assert_eq!(recorded(&socket, &meta), None);
    meta.socket_path = "/tmp/custom.sock".into();
    assert_eq!(recorded(Path::new(&meta.socket_path), &meta), None);
}

#[test]
fn per_run_metadata_replaces_previous_record_without_backup_files() {
    let temp = tempfile::tempdir().unwrap();
    let socket = temp.path().join("private.sock");
    for owner_pid in [Some(123), Some(456)] {
        let policy = TemporaryServerPolicy {
            owner_pid,
            idle_timeout_secs: 30,
        };
        let file =
            write_temporary_metadata(&socket, &temp.path().join("debug.sock"), &policy).unwrap();
        let meta: TemporaryServerMetadata =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(meta.owner_pid, owner_pid);
    }
    cleanup_temporary_metadata(&socket);
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn per_run_reexec_forwards_only_explicit_temporary_policy() {
    let names = [
        TEMP_SERVER_ENV,
        SERVER_SCOPE_ENV,
        OWNER_PID_ENV,
        TEMP_IDLE_SECS_ENV,
    ];
    let _guard = EnvGuard::capture(&names);
    for key in names {
        crate::env::remove_var(key);
    }
    let args = || {
        let mut command = std::process::Command::new("jcode");
        append_reexec_serve_args(&mut command, Path::new("/tmp/private.sock"));
        command
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(args(), ["serve", "--socket", "/tmp/private.sock"]);
    configure_temporary_server(Some(123), Some(42));
    assert_eq!(
        args(),
        [
            "serve",
            "--socket",
            "/tmp/private.sock",
            "--temporary-server",
            "--owner-pid",
            "123",
            "--temp-idle-timeout-secs",
            "42"
        ]
    );
}

#[test]
fn per_run_owner_loss_skips_timeout_but_never_skips_idle_check() {
    assert!(!temporary_shutdown_due(true, true, None, 30));
    assert!(temporary_shutdown_due(true, true, Some(Duration::ZERO), 30));
    assert!(!temporary_shutdown_due(
        true,
        false,
        Some(Duration::from_secs(29)),
        30
    ));
    assert!(temporary_shutdown_due(
        true,
        false,
        Some(Duration::from_secs(30)),
        30
    ));
    assert!(
        temporary_shutdown_due(false, true, None, 30),
        "one-shot run is command-scoped"
    );
}

#[test]
fn per_run_owner_exit_must_wait_for_clients_workers_and_detached_activity() {
    let gate = crate::runtime_activity::ActivityGate::default();
    let idle = || reserve_temporary_shutdown(&gate, 0, false, false);
    assert!(reserve_temporary_shutdown(&gate, 1, false, false).is_none());
    assert!(reserve_temporary_shutdown(&gate, 0, true, false).is_none());
    assert!(reserve_temporary_shutdown(&gate, 0, false, true).is_none());
    let turn = gate.try_enter_session("turn").unwrap();
    let callback = gate.try_enter_global().unwrap();
    assert!(idle().is_none());
    drop(turn);
    assert!(idle().is_none());
    drop(callback);
    let _shutdown = idle().expect("private daemon should now retire");
    assert!(gate.try_enter_session("late turn").is_err());
}

#[test]
fn per_run_schedule_claim_prevents_shutdown_until_delivered() {
    let _guard = EnvGuard::capture(&[
        TEMP_SERVER_ENV,
        SERVER_SCOPE_ENV,
        OWNER_PID_ENV,
        "JCODE_SOCKET",
    ]);
    configure_temporary_server(Some(4321), None);
    let gate = crate::runtime_activity::ActivityGate::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        crate::env::set_var("JCODE_SOCKET", "/tmp/custom.sock");
        assert!(reserve_per_run_delivery(&gate).await.is_none());
        crate::env::set_var("JCODE_SOCKET", per_run_socket(4321));
        let delivery = reserve_per_run_delivery(&gate).await.unwrap();
        assert!(reserve_temporary_shutdown(&gate, 0, false, false).is_none());
        drop(delivery);
        let shutdown = reserve_temporary_shutdown(&gate, 0, false, false).unwrap();
        let claim = reserve_per_run_delivery(&gate);
        tokio::pin!(claim);
        assert!(futures::poll!(&mut claim).is_pending());
        drop(shutdown);
        assert!(claim.await.is_some());
    });
}

#[tokio::test]
async fn per_run_pending_work_does_not_pin_unrelated_servers() {
    use crate::ambient::{Priority, ScheduleTarget, ScheduledItem};
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().to_owned());
    let sessions = ["attached".to_string()];
    let scheduled = ScheduledItem {
        id: "reminder".into(),
        scheduled_for: chrono::Utc::now() + chrono::Duration::hours(1),
        context: String::new(),
        priority: Priority::Normal,
        target: ScheduleTarget::Session {
            session_id: "attached".into(),
        },
        created_by_session: "elsewhere".into(),
        created_at: chrono::Utc::now(),
        working_dir: None,
        task_description: None,
        relevant_files: vec![],
        git_branch: None,
        additional_context: None,
    };
    assert!(has_pending_session_work(
        &sessions,
        &manager,
        std::slice::from_ref(&scheduled)
    ));
    assert!(!has_pending_session_work(
        &["elsewhere".into()],
        &manager,
        &[scheduled]
    ));
    let task = manager.reserve_task_info();
    manager
        .register_detached_task(
            &task,
            "test",
            None,
            "attached",
            std::process::id(),
            &chrono::Utc::now().to_rfc3339(),
            false,
            false,
        )
        .await;
    assert!(has_pending_session_work(&sessions, &manager, &[]));
    assert!(!has_pending_session_work(
        &["elsewhere".into()],
        &manager,
        &[]
    ));
}

#[cfg(unix)]
#[test]
fn current_process_is_alive() {
    assert!(process_alive(std::process::id()));
    assert!(!process_alive(0));
}

/// The non-Unix `process_alive` arm delegates to `is_process_running`, and
/// that arm only compiles in CI. Exercise the helper itself here so a wrong
/// path or signature cannot reach Windows unnoticed.
///
/// Pid 0 is deliberately not asserted against the helper: on Unix
/// `kill(0, 0)` signals the caller's whole process group and reports
/// "alive", which is why `process_alive` screens pid 0 out before calling
/// it rather than trusting it.
#[test]
fn platform_process_running_detects_this_process() {
    assert!(crate::platform::is_process_running(std::process::id()));
}
