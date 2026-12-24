// Purpose: Check the reconnect delay and reuse of the first connection.
// Invariants: An unused first connection is reaped.
// Outbound module/file tree:
// src/cli/ssh_transport/tests/reconnect.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: std [test]
// ├── external: tokio [test]
// └── src/cli/ssh_transport/tests.rs
use super::*;

#[tokio::test]
async fn accepted_socket_reuses_probe_and_preserves_buffered_bytes() {
    let mut probe = SshConnection::spawn(
        shell(&format!(
            "printf '%s' '{}'; exec cat",
            hello() + "buffered-history\n"
        )),
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    let pid = probe.child.0.id().unwrap();
    // Ensure bytes past the handshake are already in the BufReader.
    assert!(!probe.reader.fill_buf().await.unwrap().is_empty());
    let directory = private_directory().unwrap();
    let socket = directory.path().join("native.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (stop, stopped) = watch::channel(false);
    // Invalid hostname must never be contacted for the first socket.
    let manager = tokio::spawn(accept_connections(
        listener,
        SshOptions::new("unused.invalid", "jcode").unwrap(),
        stopped,
        Some(probe),
    ));
    let mut stream = UnixStream::connect(&socket).await.unwrap();
    stream.write_all(b"request\n").await.unwrap();
    let mut received = vec![0; b"buffered-history\nrequest\n".len()];
    tokio::time::timeout(Duration::from_secs(2), stream.read_exact(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received, b"buffered-history\nrequest\n");
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(3), manager)
        .await
        .unwrap()
        .unwrap();
    assert!(jcode_sys::kill(pid as i32, 0).is_err());
}

#[tokio::test]
async fn unused_probe_is_reaped_when_manager_stops() {
    let probe = SshConnection::spawn(
        shell(&format!("printf '%s' '{}'; exec sleep 60", hello())),
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    let pid = probe.child.0.id().unwrap();
    let directory = private_directory().unwrap();
    let listener = UnixListener::bind(directory.path().join("native.sock")).unwrap();
    let (stop, stopped) = watch::channel(false);
    stop.send(true).unwrap();
    tokio::time::timeout(
        Duration::from_secs(3),
        accept_connections(
            listener,
            SshOptions::new("unused.invalid", "jcode").unwrap(),
            stopped,
            Some(probe),
        ),
    )
    .await
    .unwrap();
    assert!(jcode_sys::kill(pid as i32, 0).is_err());
}

#[tokio::test]
async fn accept_errors_do_not_end_the_reconnect_loop() {
    // accept() always fails on a socket that is not listening.
    let (socket, peer) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(peer);
    socket.set_nonblocking(true).unwrap();
    let listener = UnixListener::from_std(std::os::fd::OwnedFd::from(socket).into()).unwrap();
    let (stop, stopped) = watch::channel(false);
    let mut manager = tokio::spawn(accept_connections(
        listener,
        SshOptions::new("unused.invalid", "jcode").unwrap(),
        stopped,
        None,
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut manager)
            .await
            .is_err(),
        "one failed accept must not end the loop"
    );
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(3), manager)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn reconnect_backoff_grows_caps_and_throttles_logs() {
    let now = std::time::Instant::now();
    let mut b = ReconnectBackoff::default();
    assert!(!b.blocked(now));
    let logged: Vec<bool> = (0..8).map(|_| b.fail(now)).collect();
    assert_eq!(logged, [true, true, false, true, false, false, false, true]);
    assert!(b.blocked(now + Duration::from_secs(29)));
    assert!(!b.blocked(now + Duration::from_secs(31)));
    assert_eq!(ReconnectBackoff::delay(1), Duration::from_secs(1));
    assert_eq!(ReconnectBackoff::delay(100), RECONNECT_BACKOFF_MAX);
    assert_eq!(b.succeed(), Some(8));
    assert!(!b.blocked(now));
    assert_eq!(b.succeed(), None);
}

#[test]
fn reconnect_backoff_user_submission_bypasses_only_one_attempt() {
    let now = std::time::Instant::now();
    let mut backoff = ReconnectBackoff::default();
    for _ in 0..8 {
        backoff.fail(now);
    }
    assert!(backoff.should_defer(now, false));
    assert!(!backoff.should_defer(now, true));
    assert!(backoff.should_defer(now, false));
    assert_eq!(backoff.failures, 8);
}
