// Purpose: Check startup directory reuse, concurrent leaders, completion races and waiter timeouts.
// Invariants: A leader drop must release its slot. Startup must skip servers configured for exclusive use.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/pool/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::{ConnectAttempt, SharedMcpPool};
use crate::mcp::protocol::McpConfig;
use std::sync::Arc;

#[tokio::test]
async fn issue_790_reload_reuses_default_config_directory() {
    let _guard = crate::storage::lock_test_env();
    let original_cwd = std::env::current_dir().expect("current cwd");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let home = tempfile::tempdir().expect("home tempdir");
    let first_project = tempfile::tempdir().expect("first project tempdir");
    let second_project = tempfile::tempdir().expect("second project tempdir");
    crate::env::set_var("JCODE_HOME", home.path());
    std::fs::write(
        first_project.path().join(".mcp.json"),
        r#"{"mcpServers":{"first":{"command":"first-server","shared":false}}}"#,
    )
    .expect("write first project config");
    std::fs::write(
        second_project.path().join(".mcp.json"),
        r#"{"mcpServers":{"second":{"command":"second-server","shared":false}}}"#,
    )
    .expect("write second project config");

    std::env::set_current_dir(first_project.path()).expect("set first project cwd");
    let pool = SharedMcpPool::from_default_config();
    let initially_loaded_first = pool.config().await.servers.contains_key("first");

    std::fs::write(
        first_project.path().join(".mcp.json"),
        r#"{"mcpServers":{"first-reloaded":{"command":"first-reloaded-server","shared":false}}}"#,
    )
    .expect("update first project config");

    std::env::set_current_dir(second_project.path()).expect("set second project cwd");
    let _ = pool.reload().await;
    let reloaded = pool.config().await;

    std::env::set_current_dir(original_cwd).expect("restore cwd");
    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }

    assert!(initially_loaded_first);
    assert!(!reloaded.servers.contains_key("first"));
    assert!(reloaded.servers.contains_key("first-reloaded"));
    assert!(!reloaded.servers.contains_key("second"));
}

#[tokio::test]
async fn begin_connect_deduplicates_concurrent_attempts() {
    let pool = Arc::new(SharedMcpPool::new(McpConfig::default()));

    let first = pool.begin_connect("demo").await;
    let second = pool.begin_connect("demo").await;

    let first_notify = match first {
        ConnectAttempt::Leader(notify) => notify,
        _ => panic!("first attempt should lead"),
    };
    let second_notify = match second {
        ConnectAttempt::Wait(notify) => notify,
        _ => panic!("second attempt should wait"),
    };

    assert!(Arc::ptr_eq(&first_notify, &second_notify));
}

#[tokio::test]
async fn cancelling_connection_leader_wakes_waiters_and_releases_slot() {
    let pool = SharedMcpPool::new(McpConfig::default());
    let ConnectAttempt::Leader(notify) = pool.begin_connect("slow").await else {
        panic!("first call must lead");
    };
    let guard = super::LeaderGuard {
        name: "slow".into(),
        connecting: pool.connecting.clone(),
        notify: Some(notify.clone()),
    };
    let waiting = pool.wait_for_connect("slow", &notify);
    tokio::pin!(waiting);
    assert!(futures::poll!(&mut waiting).is_pending());
    drop(guard);
    tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
        .await
        .unwrap();
    assert!(matches!(
        pool.begin_connect("slow").await,
        ConnectAttempt::Leader(_)
    ));
}

#[tokio::test]
async fn reconnect_waiter_observes_leader_completion_before_registration() {
    let pool = SharedMcpPool::new(McpConfig::default());
    let ConnectAttempt::Leader(leader) = pool.begin_connect("early").await else {
        panic!("leader");
    };
    let ConnectAttempt::Wait(waiter) = pool.begin_connect("early").await else {
        panic!("waiter");
    };
    pool.finish_connect("early", leader, Err(anyhow::anyhow!("fixture failure")))
        .await;
    tokio::time::timeout(
        std::time::Duration::from_millis(100),
        pool.wait_for_connect("early", &waiter),
    )
    .await
    .expect("an already-completed attempt must not wait for a lost notification");
}

fn sh_config(script: &str, timeout_secs: u64) -> crate::mcp::protocol::McpServerConfig {
    serde_json::from_value(serde_json::json!({
        "command": "/bin/sh", "args": ["-c", script], "timeout_secs": timeout_secs
    }))
    .unwrap()
}

#[tokio::test]
async fn waiter_gives_up_on_a_leader_that_never_finishes() {
    let pool = SharedMcpPool::new(McpConfig::default());
    let ConnectAttempt::Leader(_stuck) = pool.begin_connect("stuck").await else {
        panic!("leader");
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        pool.ensure_connected("stuck".to_string(), sh_config("true", 1)),
    )
    .await
    .expect("a waiter must be bounded by the server's request timeout");
    assert!(result.unwrap_err().contains("still connecting"));
}

#[tokio::test]
async fn dropped_leader_clears_its_connecting_entry() {
    let pool = SharedMcpPool::new(McpConfig::default());
    // An outer timeout (connect-on-call) drops the leader mid-handshake.
    let attempt = pool.ensure_connected("hang".to_string(), sh_config("exec sleep 5", 600));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(200), attempt)
            .await
            .is_err()
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while pool.connecting.lock().await.contains_key("hang") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a dropped leader must not wedge later sessions");
    assert!(matches!(
        pool.begin_connect("hang").await,
        ConnectAttempt::Leader(_)
    ));
}

#[tokio::test]
async fn connect_all_skips_non_shared_servers() {
    // Issue #557: shared:false servers are owned per-session and must not
    // be spawned in the daemon-global pool. If the pool tried to connect
    // this nonexistent command it would show up as a failure.
    let mut config = McpConfig::default();
    config.servers.insert(
        "owned-only".to_string(),
        crate::mcp::protocol::McpServerConfig {
            command: "/nonexistent/jcode-test-mcp-557".to_string(),
            args: vec![],
            env: Default::default(),
            shared: false,
            transport: None,
            url: None,
            headers: std::collections::HashMap::new(),
            enabled: None,
            disabled: None,
            timeout_secs: None,
            oauth: None,
        },
    );
    let pool = SharedMcpPool::new(config);

    let (successes, failures) = pool.connect_all().await;
    assert_eq!(successes, 0);
    assert!(
        failures.is_empty(),
        "non-shared server must be skipped, got failures: {failures:?}"
    );
}
