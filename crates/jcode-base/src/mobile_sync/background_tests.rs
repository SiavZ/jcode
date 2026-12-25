// Purpose: Check which daemon owns periodic sync and hold the loopback upload fixtures.
// Invariants: One process per home owns the periodic work and a peer takes over after it exits.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/background_tests.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/background.rs
// ├── crates/jcode-base/src/mobile_sync/background_tests/sidecar_refresh.rs
// ├── crates/jcode-base/src/mobile_sync/background_tests/uploads.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use jcode_env::EnvVarGuard;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

#[path = "background_tests/sidecar_refresh.rs"]
mod sidecar_refresh;
#[path = "background_tests/uploads.rs"]
mod uploads;

/// Another test's child process holds a copy of a released lock file from its
/// fork to its exec, so a peer may need a second try, as on a later tick.
fn claims_soon(daemon: &mut PeriodicSync, home: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !daemon.try_claim(home).unwrap() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

#[test]
fn staggered_daemons_have_one_sticky_owner_per_home() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let mut daemons: [PeriodicSync; 20] = std::array::from_fn(|_| PeriodicSync::default());
    for _ in 0..3 {
        for (index, daemon) in daemons.iter_mut().enumerate() {
            assert_eq!(daemon.try_claim(home.path()).unwrap(), index == 0);
        }
    }
    assert!(daemons[1].try_claim(other.path()).unwrap());
    // A home change releases the old lock, even when the new home is busy.
    assert!(!daemons[0].try_claim(other.path()).unwrap());
    assert!(claims_soon(&mut daemons[2], home.path()));
}

async fn request(listener: &TcpListener, expected: &str) -> TcpStream {
    request_bytes(listener, expected).await.0
}

async fn request_bytes(listener: &TcpListener, expected: &str) -> (TcpStream, Vec<u8>) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.unwrap(), 0);
    }
    assert_eq!(
        headers.lines().next().unwrap(),
        format!("{expected} HTTP/1.1")
    );
    let length = headers
        .to_ascii_lowercase()
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |value| value.parse::<usize>().unwrap());
    assert!(length <= MAX_UPLOAD_BYTES);
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).await.unwrap();
    (reader.into_inner(), bytes)
}

async fn upload_fixture(listener: &TcpListener, id: &str) -> (TcpStream, serde_json::Value) {
    let (socket, bytes) = request_bytes(listener, &format!("POST /mobile/sessions/{id}")).await;
    (socket, serde_json::from_slice(&bytes).unwrap())
}

fn enable_fixture(home: &Path, listener: &TcpListener) -> [EnvVarGuard; 3] {
    let env = [
        EnvVarGuard::set("JCODE_HOME", home),
        EnvVarGuard::set("JCODE_API_KEY", "fixture"),
        EnvVarGuard::set(
            "JCODE_API_BASE",
            format!("http://{}", listener.local_addr().unwrap()),
        ),
    ];
    DIRTY_SESSIONS.lock().unwrap().clear();
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    env
}

fn fixture(id: &str, count: usize) -> Session {
    let mut session = Session::create_with_id(id.into(), None, Some(id.into()));
    session.is_debug = false;
    for index in 0..count {
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("synthetic {index}"),
                cache_control: None,
            }],
        );
    }
    session.save().unwrap();
    session
}

async fn metadata_upload(
    client: &reqwest::Client,
    listener: &TcpListener,
    id: &str,
    succeed: bool,
) -> serde_json::Value {
    let pass = sync_once(client);
    tokio::pin!(pass);
    let (socket, body) = tokio::select! {
        result = &mut pass => panic!("sidecar refresh skipped: {result:?}"),
        request = upload_fixture(listener, id) => request,
    };
    respond(
        socket,
        if succeed { "200 OK" } else { "503 Unavailable" },
        "{}",
    )
    .await;
    assert_eq!(
        pass.await.unwrap(),
        SyncReport {
            sessions_uploaded: usize::from(succeed),
            messages_uploaded: 0,
            errors: usize::from(!succeed),
        }
    );
    assert_eq!(body["messages"], serde_json::json!([]));
    body
}

async fn no_upload(client: &reqwest::Client, listener: &TcpListener) {
    tokio::select! {
        result = sync_once(client) => assert_eq!(result.unwrap(), SyncReport::default()),
        _ = listener.accept() => panic!("unexpected upload"),
    }
}

async fn respond(mut socket: TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn entitlement_is_owner_only_and_signed_out_daemon_yields() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let _key = EnvVarGuard::set("JCODE_API_KEY", "fixture");
    let _base = EnvVarGuard::set(
        "JCODE_API_BASE",
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let client = reqwest::Client::new();
    let mut owner = PeriodicSync::default();
    let mut peer = PeriodicSync::default();
    timeout(Duration::from_secs(60), async {
        let (result, ()) = tokio::join!(owner.tick(&client), async {
            let check = request(&listener, "GET /me").await;
            respond(check, "503 Unavailable", "{}").await;
        });
        result.unwrap();
        assert!(!is_enabled());
        // Neither another daemon nor the next 20s tick should repeat /me.
        peer.tick(&client).await.unwrap();
        owner.tick(&client).await.unwrap();
        let _signed_out = EnvVarGuard::remove("JCODE_API_KEY");
        owner.tick(&client).await.unwrap();
        assert!(claims_soon(&mut peer, home.path()));
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "child fixture for periodic_owner_fails_over_across_processes"]
async fn periodic_owner_child() {
    if jcode_env::var("JCODE_MOBILE_SYNC_CHILD").as_deref() != Ok("1") {
        return;
    }
    let client = reqwest::Client::new();
    let mut owner = PeriodicSync::default();
    let first = owner.tick(&client).await.unwrap();
    assert_eq!(first.errors, 1);
    assert_eq!(
        first.sessions_uploaded, 0,
        "peer already uploaded the next candidate"
    );
    assert_eq!(
        owner.tick(&client).await.unwrap(),
        SyncReport::default(),
        "retry must back off"
    );
    println!("owner-idle");
    // The parent closes this pipe to let the child exit normally.
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

#[tokio::test]
async fn periodic_owner_fails_over_across_processes() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let _key = EnvVarGuard::set("JCODE_API_KEY", "fixture");
    let _base = EnvVarGuard::set("JCODE_API_BASE", &base);
    DIRTY_SESSIONS.lock().unwrap().clear();
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    let sessions = home.path().join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    for id in ["fresh", "slow"] {
        let mut session = Session::create_with_id(id.into(), None, None);
        session.is_debug = false;
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: id.into(),
                cache_control: None,
            }],
        );
        storage::write_json_fast(&sessions.join(format!("{id}.json")), &session).unwrap();
    }
    // Reconciliation is newest first. Hold the first request while another
    // process saves and uploads the second candidate in the same inventory.
    File::open(sessions.join("fresh.json"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    let mut child = jcode_env::tokio_command(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "mobile_sync::background::tests::periodic_owner_child",
            "--ignored",
            "--nocapture",
        ])
        .env_clear()
        .env("JCODE_MOBILE_SYNC_CHILD", "1")
        .env("JCODE_HOME", home.path())
        .env("TMPDIR", home.path())
        .env("JCODE_TEST_SESSION", "1")
        .env("JCODE_API_KEY", "fixture")
        .env("JCODE_API_BASE", base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    timeout(Duration::from_secs(60), async {
        let slow = request(&listener, "POST /mobile/sessions/slow").await;
        let background = tokio::spawn(background_sync());
        notify_session_persisted("fresh");
        // Sooner than a periodic tick could bring it, however busy the machine is.
        let fresh = timeout(
            SYNC_INTERVAL / 2,
            request(&listener, "POST /mobile/sessions/fresh"),
        )
        .await
        .unwrap();
        respond(fresh, "200 OK", "{}").await;
        while !load_state().sessions.contains_key("fresh") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        background.abort();
        assert!(background.await.unwrap_err().is_cancelled());
        respond(slow, "503 Unavailable", "{}").await;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        while !lines
            .next_line()
            .await
            .unwrap()
            .unwrap()
            .contains("owner-idle")
        {}
        assert!(!load_state().sessions.contains_key("slow"));
        let mut peer = PeriodicSync::default();
        let client = reqwest::Client::new();
        assert_eq!(peer.tick(&client).await.unwrap(), SyncReport::default());
        assert!(child.wait().await.unwrap().success()); // Closes child stdin.
        let (result, ()) = tokio::join!(peer.tick(&client), async {
            let retry = request(&listener, "POST /mobile/sessions/slow").await;
            respond(retry, "200 OK", "{}").await;
        });
        assert_eq!(result.unwrap().messages_uploaded, 1);
        assert_eq!(load_state().sessions.len(), 2);
    })
    .await
    .unwrap();
}
