// Purpose: Check pipe naming, readiness probes, listener recovery and duplex async streams.
// Invariants: Use the SDK's literal pipe names and probe live instances from threads without a Tokio runtime.
// Outbound module/file tree:
// crates/jcode-transport/src/windows/tests.rs
// ├── crates/jcode-transport/src/windows.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static BUSY_PIPE_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Jcode Desktop drives the SDK from plain `std::thread`s, where tokio's
/// named-pipe client panics with "there is no reactor running". The two
/// synchronous probes must therefore stay off the tokio client API.
///
/// The pipe has to be a real, bound one: an absent pipe makes the open fail
/// before tokio reaches the reactor registration, so probing a missing
/// endpoint would pass with or without the fix and prove nothing.
///
/// The test itself is a `#[tokio::test]` so that `Listener::bind` has a
/// runtime, while the `std::thread` doing the probe deliberately has none.
/// That split is the situation this bug is about: the server owns a runtime,
/// the synchronous probes are called from plain threads that do not.
#[tokio::test]
async fn sync_pipe_probes_do_not_panic_without_a_tokio_reactor() {
    let path = std::env::temp_dir().join(format!(
        "jcode-plain-thread-probe-{}-{}.sock",
        std::process::id(),
        BUSY_PIPE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _listener = Listener::bind(&path).expect("bind named pipe");

    // A second, separately bound pipe for `remove_socket`. Probing consumes
    // the only available instance of a pipe, so reusing `path` would let the
    // second probe return ERROR_PIPE_BUSY and never reach the code under
    // test, which is exactly the coverage a single shared pipe left out.
    let remove_path = std::env::temp_dir().join(format!(
        "jcode-plain-thread-remove-{}-{}.sock",
        std::process::id(),
        BUSY_PIPE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _remove_listener = Listener::bind(&remove_path).expect("bind second named pipe");

    let probe = path.clone();
    let remove_probe = remove_path.clone();
    let joined = std::thread::spawn(move || {
        let reachable = is_socket_path(&probe);
        remove_socket(&remove_probe);
        reachable
    })
    .join();

    assert!(
        joined.is_ok(),
        "probing a live pipe on a plain thread panicked: {:?}",
        joined.err()
    );
    assert_eq!(
        joined.expect("thread joined"),
        true,
        "a bound named pipe must be reported as a live endpoint"
    );
}

/// The TypeScript SDK derives this name independently, so the two must
/// agree exactly or a Windows client dials a pipe nobody is listening on.
/// Pinning literal values here gives that duplicate a fixed contract to
/// match, and `pipe-name.test.ts` asserts the same strings.
#[test]
fn pipe_name_matches_the_typescript_sdk() {
    for (path, expected) in [
        (
            r"C:\Users\jeremy\AppData\Local\jcode\run\jcode-api.sock",
            r"\\.\pipe\jcode-api-5e00c01702e8cfe4",
        ),
        (r"C:\a\b\jcode.sock", r"\\.\pipe\jcode-52dfdb00b2f35a71"),
        (
            r"C:/Users/Éva/jcode-api.sock",
            r"\\.\pipe\jcode-api-5e1dbcc787623daf",
        ),
    ] {
        assert_eq!(
            path_to_pipe_name(Path::new(path)),
            expected,
            "pipe name for {path} drifted from the SDK's derivation"
        );
    }
}

#[test]
fn pipe_name_is_stable_and_normalizes_case_and_separators() {
    let a = path_to_pipe_name(Path::new(r"C:\Temp\Jcode\server.sock"));
    let b = path_to_pipe_name(Path::new("c:/temp/jcode/server.sock"));
    assert_eq!(a, b, "pipe names should be normalized consistently");
    assert!(
        a.starts_with(r"\\.\pipe\server-"),
        "unexpected pipe name: {}",
        a
    );
}

#[test]
fn pipe_name_falls_back_when_stem_is_empty() {
    let name = path_to_pipe_name(Path::new("..."));
    assert!(
        name.starts_with(r"\\.\pipe\jcode-"),
        "unexpected pipe name: {}",
        name
    );
}

#[tokio::test]
async fn stream_pair_round_trips_bytes() {
    let (mut a, mut b) = stream_pair().expect("create stream pair");
    a.write_all(b"ping").await.expect("write to pipe");
    a.flush().await.expect("flush pipe");

    let mut buf = [0u8; 4];
    b.read_exact(&mut buf).await.expect("read from pipe");
    assert_eq!(&buf, b"ping");
}

#[tokio::test]
async fn split_stream_supports_concurrent_read_and_write() {
    let (a, mut b) = stream_pair().expect("create stream pair");
    let (mut read, mut write) = a.into_split();

    let peer = tokio::spawn(async move {
        let mut request = [0u8; 4];
        b.read_exact(&mut request).await.expect("read request");
        assert_eq!(&request, b"ping");
        b.write_all(b"pong").await.expect("write response");
        b.flush().await.expect("flush response");
    });

    let exchange = async {
        write.write_all(b"ping").await.expect("write request");
        write.flush().await.expect("flush request");
        let mut response = [0u8; 4];
        read.read_exact(&mut response).await.expect("read response");
        assert_eq!(&response, b"pong");
    };

    tokio::time::timeout(std::time::Duration::from_secs(5), exchange)
        .await
        .expect("split stream exchange should not stall");
    peer.await.expect("peer task");
}

/// Exercise the exact cold-start race: a synchronous readiness probe
/// closes its client handle before the server polls ConnectNamedPipe.
#[tokio::test]
async fn accept_survives_closed_readiness_probes() {
    let path = std::env::temp_dir().join(format!(
        "jcode-closed-probe-{}-{}.sock",
        std::process::id(),
        BUSY_PIPE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut listener = Listener::bind(&path).expect("bind named pipe");

    for _ in 0..8 {
        assert!(
            is_socket_path(&path),
            "probe must open the waiting instance"
        );
        // Mio treats ERROR_NO_DATA during ConnectNamedPipe as an accepted
        // but already closed stream. Consume that probe just as the server
        // does, then prove a real client can still exchange data.
        let (mut probe, _) = listener.accept().await.expect("accept closed probe");
        let mut byte = [0];
        let read = tokio::time::timeout(std::time::Duration::from_secs(5), probe.read(&mut byte))
            .await
            .expect("closed probe read must not hang");
        assert!(
            matches!(read, Ok(0)) || read.is_err_and(|e| e.kind() == io::ErrorKind::BrokenPipe),
            "closed readiness probe should report EOF or broken pipe"
        );
        drop(probe);

        let exchange = async {
            let server = async {
                let (mut stream, _) = listener.accept().await.expect("accept after probe");
                let mut request = [0; 4];
                stream.read_exact(&mut request).await.expect("read request");
                assert_eq!(&request, b"ping");
                stream.write_all(b"pong").await.expect("write response");
            };
            let client = async {
                let mut stream = Stream::connect(&path).await.expect("connect after probe");
                stream.write_all(b"ping").await.expect("write request");
                let mut response = [0; 4];
                stream
                    .read_exact(&mut response)
                    .await
                    .expect("read response");
                assert_eq!(&response, b"pong");
            };
            tokio::join!(server, client);
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), exchange)
            .await
            .expect("listener must remain usable after a closed probe");
    }
}

#[tokio::test]
async fn accepted_client_disconnect_does_not_stop_listener() {
    let path = std::env::temp_dir().join(format!(
        "jcode-client-disconnect-{}-{}.sock",
        std::process::id(),
        BUSY_PIPE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut listener = Listener::bind(&path).expect("bind named pipe");
    for _ in 0..8 {
        let client = Stream::connect(&path).await.expect("connect client");
        let (mut server, _) = listener.accept().await.expect("accept client");
        drop(client);
        let mut byte = [0];
        let read = tokio::time::timeout(std::time::Duration::from_secs(5), server.read(&mut byte))
            .await
            .expect("disconnected read must not hang");
        assert!(
            matches!(read, Ok(0)) || read.is_err_and(|e| e.kind() == io::ErrorKind::BrokenPipe),
            "closed client should report EOF or broken pipe"
        );
    }
}

#[tokio::test]
async fn busy_pipe_is_reported_as_a_live_socket_path() {
    let path = std::env::temp_dir().join(format!(
        "jcode-busy-pipe-probe-{}-{}.sock",
        std::process::id(),
        BUSY_PIPE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _listener = Listener::bind(&path).expect("bind named pipe");
    let _client = Stream::connect(&path).await.expect("occupy named pipe");

    assert!(
        is_socket_path(&path),
        "a busy named pipe must still be recognized as a live server endpoint"
    );
}
