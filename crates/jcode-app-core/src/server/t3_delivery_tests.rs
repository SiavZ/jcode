// Purpose: Exercise the recorded T3 command, fallback binary, environment isolation and completion outcomes with a stub.
// Invariants: Retry failed posts through the session but avoid duplicate wakes after timeouts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/t3_delivery_tests.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! deliver background completions once to their captured T3 thread.
use super::*;

/// How the stub `t3` is reached.
#[cfg(unix)]
#[derive(PartialEq)]
enum T3Stub {
    /// The T3 binary T3 named: `/bin/sh` running the stub as its entrypoint.
    StoredNode,
    /// The stored binary is gone (T3 updated); the stub is `t3` on PATH.
    OnPath,
}

/// T3 closes a session: its `jcode acp` client set the env, then disconnects,
/// which removes the live session; a background task finishes afterwards.
/// Returns what the stub `t3` recorded (one `args | stdin` record per post,
/// then whatever `stub_tail` appends to `$OUT`) and how many daemon wakes
/// were queued for the session.
#[cfg(unix)]
async fn complete_after_t3_close(sid: &str, stub_tail: &str, stub: T3Stub) -> (String, usize) {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().expect("create temporary JCODE_HOME");
    let _home_guard = ScopedEnvVar::set("JCODE_HOME", home.path());
    let bin = home.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let (script, out) = (bin.join("t3"), home.path().join("posts"));
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nOUT='{}'\n{{ printf '%s ' \"$@\"; printf '| '; cat; printf '\\n'; }} >> \"$OUT\"\n{stub_tail}\n",
            out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &jcode_env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let _path_guard = (stub == T3Stub::OnPath).then(|| ScopedEnvVar::set("PATH", path));
    crate::session::Session::create_with_id(sid.to_string(), None, None)
        .save_prepared()
        .unwrap();
    let agent = test_agent(Arc::new(StreamingMockProvider::default())).await;
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(sid.to_owned(), agent)]),
    ));
    let mut env = HashMap::from([("T3CODE_THREAD_ID".into(), "thread-closed".into())]);
    match stub {
        T3Stub::StoredNode => {
            env.insert("T3_ACP_MCP_NODE".into(), "/bin/sh".into());
            env.insert("T3_ACP_MCP_ENTRYPOINT".into(), script.display().to_string());
        }
        T3Stub::OnPath => {
            env.insert(
                "T3_ACP_MCP_NODE".into(),
                home.path().join("gone/t3").display().to_string(),
            );
        }
    }
    crate::server::set_live_session_env(&sessions, sid, env)
        .await
        .unwrap();
    remove_session_entry(&sessions, sid)
        .await
        .expect("session was live");
    let task = crate::bus::BackgroundTaskCompleted {
        task_id: format!("{sid}-task"),
        tool_name: "bash".into(),
        display_name: None,
        session_id: sid.into(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done".into(),
        output_file: "task.output".into(),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    };
    let (swarm_tx, _) = broadcast::channel(8);
    crate::server::background_tasks::dispatch_background_task_completion(
        &task,
        &sessions,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(std::collections::VecDeque::new())),
        &Arc::new(std::sync::atomic::AtomicU64::new(0)),
        &swarm_tx,
    )
    .await;
    // The post, and any fallback wake, runs detached.
    let post = crate::server::background_tasks::DETACHED_T3_POSTS
        .lock()
        .unwrap()
        .remove(sid)
        .expect("a detached T3 post was started");
    post.await.expect("the detached post must not panic");
    crate::session_env::record_t3_host_env(sid, &HashMap::new());
    let wakes = crate::soft_interrupt_store::load(sid).unwrap().len();
    (std::fs::read_to_string(&out).unwrap_or_default(), wakes)
}

#[cfg(unix)]
#[tokio::test]
async fn completion_after_t3_close_posts_once_to_its_thread() {
    let (posts, wakes) = complete_after_t3_close("t3-close-posted", "", T3Stub::StoredNode).await;
    // The stdin markdown spans lines: count posts by their arguments.
    assert_eq!(posts.matches("thread send ").count(), 1, "{posts}");
    assert!(
        posts.starts_with("thread send thread-closed - | "),
        "{posts}"
    );
    assert!(posts.contains("t3-close-posted-task"), "{posts}");
    assert_eq!(
        wakes, 0,
        "a posted completion must not also wake the session"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn completion_after_t3_close_wakes_the_session_when_the_post_fails() {
    let (posts, wakes) =
        complete_after_t3_close("t3-close-failed", "exit 1", T3Stub::StoredNode).await;
    assert_eq!(posts.matches("thread send ").count(), 1, "{posts}");
    assert_eq!(wakes, 1, "a failed post must fall back to the daemon wake");
}

#[cfg(unix)]
#[tokio::test]
async fn completion_after_t3_close_does_not_wake_after_a_post_timeout() {
    // The test post timeout is 2s; `exec` lets the kill reach the sleep.
    let (posts, wakes) =
        complete_after_t3_close("t3-close-timeout", "exec sleep 10", T3Stub::StoredNode).await;
    assert_eq!(posts.matches("thread send ").count(), 1, "{posts}");
    assert_eq!(
        wakes, 0,
        "T3 may have a timed-out post, so no second delivery"
    );
}

/// The daemon may have been started by `jcode acp` under some T3 thread and
/// inherited its MCP token and `T3CODE_*`; a post for another thread must
/// carry neither, nor the daemon's provider keys.
#[cfg(unix)]
#[tokio::test]
async fn t3_post_passes_only_the_record_and_basic_env() {
    let _token = ScopedEnvVar::set("T3_ACP_MCP_AUTHORIZATION", "Bearer inherited-token");
    let _port = ScopedEnvVar::set("T3CODE_PORT", "1");
    let _key = ScopedEnvVar::set("ANTHROPIC_API_KEY", "inherited-api-key");
    let (posts, _) =
        complete_after_t3_close("t3-close-env", "env >> \"$OUT\"", T3Stub::StoredNode).await;
    assert!(posts.contains("T3CODE_THREAD_ID=thread-closed"), "{posts}");
    assert!(posts.contains("ELECTRON_RUN_AS_NODE=1"), "{posts}");
    assert!(posts.contains("\nPATH="), "{posts}");
    for leaked in ["inherited-token", "T3CODE_PORT", "inherited-api-key"] {
        assert!(!posts.contains(leaked), "{leaked} reached t3: {posts}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn t3_post_uses_t3_on_path_when_the_stored_binary_is_gone() {
    let (posts, wakes) = complete_after_t3_close("t3-close-gone", "", T3Stub::OnPath).await;
    assert!(
        posts.starts_with("thread send thread-closed - | "),
        "{posts}"
    );
    assert_eq!(wakes, 0, "the retried post succeeded");
}
