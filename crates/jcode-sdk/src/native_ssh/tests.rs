// Purpose: Exercise the native SSH handshake, pinned key matching and channel frame bridge.
// Invariants: An untrusted key or certificate is rejected even when its subject key matches.
// Outbound module/file tree:
// crates/jcode-sdk/src/native_ssh/tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/cloud/types.rs
// ├── crates/jcode-sdk/src/native_ssh.rs
// ├── external: rand [test]
// ├── external: russh [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

struct TestSshServer {
    authorized: russh::keys::PublicKey,
}

impl russh::server::Handler for TestSshServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: russh::server::VerifiedPublicKey<'_>,
    ) -> std::result::Result<russh::server::Auth, Self::Error> {
        Ok(
            if user == "test" && key.public_key.key_data() == self.authorized.key_data() {
                russh::server::Auth::Accept
            } else {
                russh::server::Auth::reject()
            },
        )
    }

    async fn channel_open_session(
        &mut self,
        _channel: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> std::result::Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: russh::ChannelId,
        command: &[u8],
        session: &mut russh::server::Session,
    ) -> std::result::Result<(), Self::Error> {
        assert!(String::from_utf8_lossy(command).ends_with("api --stdio"));
        session.channel_success(channel)?;
        session.data(channel, b"encrypted SSH channel ready\n".to_vec())?;
        Ok(())
    }
}

#[tokio::test]
async fn ed25519_handshake_auth_exec_and_wrong_pin() {
    let host = NativeSshKey::generate("host").unwrap();
    let client = NativeSshKey::generate("client").unwrap();
    let config = Arc::new(russh::server::Config {
        keys: vec![(*host.private).clone()],
        ..Default::default()
    });
    for correct_pin in [true, false] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = Arc::clone(&config);
        let authorized = client.private.public_key().clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(session) =
                russh::server::run_stream(config, stream, TestSshServer { authorized }).await
            {
                let _ = session.await;
            }
        });
        let options = NativeSshOptions::new(
            CloudTarget {
                address: addr.ip(),
                port: addr.port(),
                user: "test".into(),
                host_keys: vec![host.public_openssh().into()],
            },
            client.clone(),
        );
        let pinned = if correct_pin { &host } else { &client };
        let mismatch = Arc::new(AtomicBool::new(false));
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            open(
                &options,
                vec![pinned.private.public_key().clone()],
                Arc::clone(&mismatch),
                &options.remote_command().unwrap(),
            ),
        )
        .await
        .unwrap();
        if correct_pin {
            let (session, mut channel) = result.unwrap();
            let data = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    if let Some(russh::ChannelMsg::Data { data }) = channel.wait().await {
                        break data;
                    }
                }
            })
            .await
            .unwrap();
            assert_eq!(&data[..], b"encrypted SSH channel ready\n");
            assert!(!mismatch.load(Ordering::Relaxed));
            session
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await
                .unwrap();
        } else {
            assert!(result.is_err());
            assert!(mismatch.load(Ordering::Relaxed));
        }
        server.abort();
    }
}

#[test]
fn keys_are_fresh_openssh_ed25519_with_safe_comment() {
    let a = NativeSshKey::generate("jcode ios\n").unwrap();
    let b = NativeSshKey::generate("x").unwrap();
    assert!(a.public_openssh().starts_with("ssh-ed25519 "));
    assert!(a.public_openssh().ends_with(" jcodeios"));
    assert_ne!(a.public_openssh(), b.public_openssh());
}

#[test]
fn rejects_unpinned_and_unsafe_options() {
    let key = NativeSshKey::generate("t").unwrap();
    let target = CloudTarget {
        address: "127.0.0.1".parse().unwrap(),
        port: 1,
        user: "u".into(),
        host_keys: vec!["ssh-ed25519 notbase64!".into()],
    };
    let err = NativeSshTransport::connect(&NativeSshOptions::new(target.clone(), key.clone()))
        .err()
        .unwrap();
    assert_eq!(err.kind, ErrorKind::InvalidOption);
    let mut opts = NativeSshOptions::new(target, key);
    opts.remote_binary = "-oProxyCommand=x".into();
    assert!(opts.remote_command().is_err());
}

#[tokio::test]
async fn pinned_subject_does_not_implicitly_trust_host_certificates() {
    use russh::client::Handler;
    use russh::keys::ssh_key::certificate::{Builder, CertType};
    let host = NativeSshKey::generate("host").unwrap();
    let ca = NativeSshKey::generate("untrusted-ca").unwrap();
    let mut builder = Builder::new_with_random_nonce(
        &mut rand::rng(),
        host.private.public_key().clone(),
        0,
        u64::MAX,
    )
    .unwrap();
    builder.cert_type(CertType::Host).unwrap();
    builder.valid_principal("localhost").unwrap();
    let cert = builder.sign(&*ca.private).unwrap();
    let mismatch = Arc::new(AtomicBool::new(false));
    let mut handler = PinnedHost {
        keys: vec![host.private.public_key().clone()],
        mismatch: Arc::clone(&mismatch),
    };
    assert!(!handler.check_server_key(&cert.into()).await.unwrap());
    assert!(mismatch.load(Ordering::Relaxed));
}

#[tokio::test]
async fn host_key_mismatch_is_recorded_without_poisonable_state() {
    use russh::client::Handler;
    let mismatch = Arc::new(AtomicBool::new(false));
    let mut handler = PinnedHost {
        keys: Vec::new(),
        mismatch: Arc::clone(&mismatch),
    };
    let key = NativeSshKey::generate("host").unwrap();
    assert!(
        !handler
            .check_server_key(&key.private.public_key().clone().into())
            .await
            .unwrap()
    );
    assert!(mismatch.load(Ordering::Relaxed));
}

/// The reader/writer bridge speaks the SDK protocol end to end.
#[test]
fn channel_bridge_carries_frames_to_the_client() {
    use crate::api::{API_VERSION_MAJOR, ApiEvent, ServerFrame};
    let (in_tx, in_rx) = mpsc::channel();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
    let transport = NativeSshTransport {
        incoming: in_rx,
        outgoing: out_tx,
    };
    std::thread::spawn(move || {
        let Some(Outgoing::Data(hello)) = out_rx.blocking_recv() else {
            panic!()
        };
        let hello: serde_json::Value = serde_json::from_slice(&hello).unwrap();
        let frame = ServerFrame {
            v: API_VERSION_MAJOR,
            reply_to: hello["id"].as_u64(),
            event: ApiEvent::HelloOk {
                version: API_VERSION_MAJOR,
                server: "fake".into(),
                capabilities: vec![],
            },
        };
        let mut line = serde_json::to_vec(&frame).unwrap();
        line.push(b'\n');
        // Split across chunks to exercise buffering.
        let (a, b) = line.split_at(5);
        in_tx.send(a.to_vec()).unwrap();
        in_tx.send(b.to_vec()).unwrap();
        while let Some(m) = out_rx.blocking_recv() {
            if matches!(m, Outgoing::Close) {
                break;
            }
        }
    });
    let client = JcodeClient::connect_with(
        Box::new(transport),
        ConnectOptions {
            socket_path: Some(std::path::PathBuf::new()),
            ensure_runtime: false,
            ..ConnectOptions::default()
        },
    )
    .unwrap();
    drop(client);
}
