// Purpose: Drive startup capture, subscribe and account application through a local daemon socket.
// Invariants: Correlate replies by request ID and verify the saved account survives a rename without inference.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_socket_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Verify receipt bootstrap, responsiveness and persistence over a real daemon socket.
use super::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn encode(request: &Request) -> String {
    serde_json::to_string(request).unwrap() + "\n"
}
async fn read_result(reader: &mut BufReader<crate::transport::ReadHalf>, id: u64) -> ServerEvent {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            let event: ServerEvent = serde_json::from_str(&line).unwrap();
            if matches!(&event, ServerEvent::Error { .. }) { panic!("unexpected bootstrap error: {event:?}"); }
            if matches!(&event, ServerEvent::RuntimeCommandResult { id: actual, .. } | ServerEvent::History { id: actual, .. } | ServerEvent::Pong { id: actual, .. } if *actual == id) { return event; }
        }
    }).await.unwrap()
}

#[tokio::test]
async fn real_socket_captures_before_subscribe_then_applies_without_inference() {
    for dormant in [false, true] {
        let home = Home::new();
        let label = saved(Family::OpenAi, "socket-original", "offline-socket");
        let target = dormant.then(|| {
            let mut session = crate::session::Session::create(None, None);
            session.save_prepared().unwrap();
            session.id
        });
        let input = input(
            vec![label.clone()],
            target
                .as_ref()
                .map(|session| crate::id::extract_session_name(session).unwrap().to_owned()),
        );
        let socket = home._sandbox.root().join("startup.sock");
        let server = super::super::super::Server::new_with_paths(
            Arc::new(Api::new(Family::OpenAi, CredentialMode::ApiKey)),
            socket.clone(),
            socket.with_extension("debug"),
        );
        let runtime = super::super::super::runtime::ServerRuntime::from_server(&server);
        let accept =
            runtime.spawn_main_accept_loop(crate::transport::Listener::bind(&socket).unwrap());
        let stream = crate::transport::Stream::connect(&socket).await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        writer
            .write_all(encode(&request(&input, "startup-capture")).as_bytes())
            .await
            .unwrap();
        let ServerEvent::RuntimeCommandResult { data, .. } = read_result(&mut reader, 7).await
        else {
            unreachable!()
        };
        assert_eq!(
            data["startup_account"]["session_id"],
            serde_json::json!(target)
        );
        auth::codex::rename_account(&label, "socket-renamed").unwrap();
        saved(Family::OpenAi, &label, "offline-replacement");
        let mut subscribe = subscribe(&input);
        if let Request::Subscribe {
            target_session_id, ..
        } = &mut subscribe
        {
            *target_session_id = target.clone();
        }
        writer
            .write_all(encode(&subscribe).as_bytes())
            .await
            .unwrap();
        writer
            .write_all(encode(&Request::GetHistory { id: 9 }).as_bytes())
            .await
            .unwrap();
        let ServerEvent::History { session_id, .. } = read_result(&mut reader, 9).await else {
            unreachable!()
        };
        assert!(target.as_ref().is_none_or(|target| target == &session_id));
        writer
            .write_all(
                encode(&Request::RuntimeCommand {
                    id: 10,
                    command: "ssh_account".into(),
                    args: vec!["startup-apply".into(), input.attempt.clone()],
                })
                .as_bytes(),
            )
            .await
            .unwrap();
        let ServerEvent::RuntimeCommandResult { data, .. } = read_result(&mut reader, 10).await
        else {
            unreachable!()
        };
        assert_eq!(data["startup_account"]["session_id"], session_id);
        assert_eq!(data["startup_account"]["applied"], true);
        assert_eq!(
            crate::session::Session::load(&session_id)
                .unwrap()
                .account_pins["openai"]
                .label,
            "socket-renamed"
        );
        writer
            .write_all(encode(&Request::GetHistory { id: 11 }).as_bytes())
            .await
            .unwrap();
        let ServerEvent::History { account_labels, .. } = read_result(&mut reader, 11).await else {
            unreachable!()
        };
        assert!(
            account_labels
                .iter()
                .any(|info| info.label.as_deref() == Some("socket-renamed"))
        );
        drop(writer);
        drop(reader);
        runtime.shutdown().await;
        accept.await.unwrap();
    }
}
