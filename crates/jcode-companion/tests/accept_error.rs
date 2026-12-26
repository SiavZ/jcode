#![cfg(unix)]

use jcode_base::companion_client::{CompanionRequest, request_at};
use jcode_companion::{CompanionOptions, run};
use jcode_env::EnvVarGuard;
use std::os::unix::net::UnixStream;
use std::time::Duration;

// Keep this in its own test binary: the open-file limit is process-wide.
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "isolated test home")]
async fn a_failed_accept_does_not_stop_the_companion() {
    let _env_lock = jcode_base::storage::lock_test_env();
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let socket = root.path().join("run").join("companion.sock");
    let _home = EnvVarGuard::set("JCODE_HOME", root.path());
    let _test_session = EnvVarGuard::set("JCODE_TEST_SESSION", "1");

    let server = run(CompanionOptions {
        socket: socket.clone(),
        voice: false,
        browser_updates: false,
        lid: false,
        ..Default::default()
    });
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => panic!("companion exited: {result:?}"),
        () = async {
            while UnixStream::connect(&socket).is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        } => {}
    }

    // The connection waits in the backlog, then accept() has no descriptor for it.
    let _waiting = UnixStream::connect(&socket).unwrap();
    let (soft, hard) = jcode_sys::nofile_limit().unwrap();
    jcode_sys::set_nofile_limit(3, hard).unwrap();
    let during = tokio::time::timeout(Duration::from_millis(200), &mut server).await;
    jcode_sys::set_nofile_limit(soft, hard).unwrap();
    assert!(during.is_err(), "companion exited: {during:?}");

    let status = tokio::task::spawn_blocking(move || {
        request_at(&socket, &CompanionRequest::Status, Duration::from_secs(10))
    });
    tokio::select! {
        result = &mut server => panic!("companion exited: {result:?}"),
        response = status => assert!(response.unwrap().unwrap().ok),
    }
}
