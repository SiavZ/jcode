//! Purpose: Provide the scripted daemon fixture and check opt-in, usage and approval routing.
//! Invariants: Fixtures use private streams. No live daemon, provider or socket is touched.
//! Outbound module/file tree:
//! src/cli/acp/jcode_ext_tests.rs
//! ├── crates/jcode-base/src/protocol.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tokio [test]
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/jcode_ext.rs
//! ├── src/cli/acp/jcode_ext_idle_tests.rs
//! ├── src/cli/acp/jcode_ext_subagent_tests.rs
//! ├── src/cli/acp/jcode_ext_tests/observer.rs
//! └── src/cli/acp/jcode_ext_tests/steering.rs
use super::jcode_ext::{SessionExt, account_usage, opted_in};
use super::*;
use crate::protocol::{AccountUsageSnapshot, NotificationType};
use tokio::io::DuplexStream;

mod observer;
mod steering;

const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

struct Fixture {
    runtime: AcpRuntime,
    session: Arc<DaemonSession>,
    requests: BufReader<ReadHalf>,
    events: WriteHalf,
    output: BufReader<DuplexStream>,
}

impl Fixture {
    async fn new(extensions: &[&str]) -> Self {
        let (client, peer) = crate::transport::stream_pair().unwrap();
        let (reader, writer) = client.into_split();
        let session = Arc::new(DaemonSession::new("parent".into(), reader, writer, 1));
        let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
        let (output, capture) = tokio::io::duplex(1 << 20);
        runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
        runtime
            .jcode_ext
            .set(extensions.iter().map(|s| s.to_string()).collect())
            .unwrap();
        runtime
            .sessions
            .lock()
            .await
            .insert("parent".into(), session.clone());
        let (requests, events) = peer.into_split();
        Self {
            runtime,
            session,
            requests: BufReader::new(requests),
            events,
            output: BufReader::new(capture),
        }
    }

    async fn rpc(&self, line: Value) {
        self.runtime
            .handle_message(JsonRpcMessage::parse(&line.to_string()).unwrap())
            .await
            .unwrap();
    }

    async fn prompt(&self) {
        self.runtime
            .handle_session_prompt(
                JsonRpcMessage::parse(
                    &json!({"jsonrpc":"2.0","id":10,"method":"session/prompt",
                    "params":{"sessionId":"parent","prompt":[{"type":"text","text":"hello"}]}})
                    .to_string(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
    }

    async fn steer(&self, rpc_id: u64) {
        self.rpc(json!({"jsonrpc":"2.0","id":rpc_id,"method":"_jcode/steer",
            "params":{"sessionId":"parent","clientId":"s1","prompt":[{"type":"text","text":"also X"}]}}))
        .await;
    }

    /// Next request the ACP layer wrote to the daemon, past the approval
    /// routing that brackets each prompt.
    async fn request(&mut self) -> Request {
        loop {
            let mut line = String::new();
            tokio::time::timeout(WAIT, self.requests.read_line(&mut line))
                .await
                .expect("expected a daemon request")
                .unwrap();
            match serde_json::from_str(&line).unwrap() {
                Request::SetToolApproval { .. } => continue,
                request => return request,
            }
        }
    }

    /// Next daemon request, approval routing included.
    async fn raw_request(&mut self) -> Request {
        let mut line = String::new();
        tokio::time::timeout(WAIT, self.requests.read_line(&mut line))
            .await
            .expect("expected a daemon request")
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn event(&mut self, event: Value) {
        self.events
            .write_all(format!("{event}\n").as_bytes())
            .await
            .unwrap();
    }

    /// Next JSON-RPC frame the ACP layer wrote to its client.
    async fn out(&mut self) -> Value {
        let mut line = String::new();
        tokio::time::timeout(WAIT, self.output.read_line(&mut line))
            .await
            .expect("expected ACP output")
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// Until the prompt saw the daemon's busy refusal and waits.
    async fn wait_queued(&self) {
        tokio::time::timeout(WAIT, async {
            while !self.session.prompt_queued.load(Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the prompt never queued");
    }

    /// Start a prompt and a steer; returns the soft interrupt's request id.
    async fn prompt_and_steer(&mut self) -> u64 {
        self.prompt().await;
        assert!(matches!(
            self.request().await,
            Request::Message { id: 1, .. }
        ));
        self.steer(11).await;
        let Request::SoftInterrupt {
            id,
            content,
            client_id,
            ..
        } = self.request().await
        else {
            panic!("expected soft interrupt");
        };
        assert_eq!(
            (content.as_str(), client_id.as_deref()),
            ("also X", Some("s1"))
        );
        let reply = self.out().await;
        assert_eq!(reply["id"], 11);
        assert_eq!(reply["result"], json!({"queued": true, "clientId": "s1"}));
        id
    }
}

fn steer_update(frame: &Value) -> (&str, Option<&str>) {
    assert_eq!(frame["method"], "_jcode/steer_update", "{frame}");
    assert_eq!(frame["params"]["clientId"], "s1");
    assert_eq!(frame["params"]["content"], "also X");
    (
        frame["params"]["status"].as_str().unwrap(),
        frame["params"]["point"].as_str(),
    )
}

#[test]
fn announcement_and_opt_in_list_known_extensions_only() {
    let full = initialize_result(&json!({}), AcpProfile::Full);
    let jcode = &full["agentCapabilities"]["_meta"]["jcode"];
    assert_eq!(jcode["profile"], "full");
    assert_eq!(jcode["extensionVersion"], 1);
    assert_eq!(
        jcode["extensions"],
        json!([
            "raw_server_event",
            "steer",
            "subagents",
            "background_tasks",
            "usage",
            "turns",
            "uncached_prompt_usage"
        ])
    );
    let params =
        json!({"clientCapabilities":{"_meta":{"jcode":{"extensions":["steer","bogus","usage"]}}}});
    assert_eq!(opted_in(&params), vec!["steer", "usage"]);
    assert!(opted_in(&json!({"clientCapabilities":{}})).is_empty());
}

#[tokio::test]
async fn initialize_records_the_client_opt_in() {
    let mut fx = Fixture::new(&[]).await;
    // A fresh runtime: the fixture's opt-in was already set, so use another one.
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, _capture) = tokio::io::duplex(1 << 16);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let message = JsonRpcMessage::parse(
        &json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":1,"clientCapabilities":{"_meta":{"jcode":{"extensions":["subagents"]}}}}})
        .to_string(),
    )
    .unwrap();
    // No extension is on, so nothing of it is written, until the reply that lists it is.
    let stdout = Arc::clone(&runtime.stdout);
    let blocked = stdout.lock().await;
    let mut initialize = Box::pin(runtime.handle_message(message));
    let wait = std::time::Duration::from_millis(50);
    assert!(tokio::time::timeout(wait, &mut initialize).await.is_err());
    assert!(!runtime.ext_enabled("subagents"), "on before its reply");
    drop(blocked);
    initialize.await.unwrap();
    assert!(runtime.ext_enabled("subagents"));
    assert!(!runtime.ext_enabled("steer"));
    // Without opt-in nothing is written.
    fx.runtime
        .write_ext_notes(vec![("steer", "_jcode/steer_update", json!({}))])
        .await
        .unwrap();
    fx.rpc(json!({"jsonrpc":"2.0","id":5,"method":"_jcode/steer",
        "params":{"sessionId":"parent","prompt":[{"type":"text","text":"x"}]}}))
        .await;
    assert_eq!(
        fx.out().await["id"],
        5,
        "the steer error is the first frame"
    );
}

#[tokio::test]
async fn usage_limit_error_carries_structured_data() {
    let mut fx = Fixture::new(&[]).await;
    fx.prompt().await;
    assert!(matches!(fx.request().await, Request::Message { id: 1, .. }));
    fx.event(json!({"type":"error","id":1,"message":"limit hit","retry_after_secs":60,"server_resumes":true}))
        .await;
    let error = fx.out().await["error"].clone();
    assert_eq!(error["message"], "limit hit");
    let data = &error["data"]["jcode"];
    assert_eq!(data["kind"], "usage_limit");
    assert_eq!(data["retryAfterSecs"], 60);
    assert_eq!(data["serverResumes"], true);
    assert!(data["resetsAt"].as_str().unwrap().ends_with('Z'));
    // A plain failure stays a plain error.
    fx.prompt().await;
    let Request::Message { id, .. } = fx.request().await else {
        panic!()
    };
    fx.event(json!({"type":"error","id":id,"message":"boom"}))
        .await;
    assert!(fx.out().await["error"].get("data").is_none());
}

#[tokio::test]
async fn notifications_flow_from_the_prompt_stream_only_when_opted_in() {
    let started = "**Background task started** `bg1` · `shell: sleep probe`";
    for opted in [true, false] {
        let mut fx = Fixture::new(if opted { &["background_tasks"] } else { &[] }).await;
        fx.prompt().await;
        assert!(matches!(fx.request().await, Request::Message { id: 1, .. }));
        fx.event(json!({"type":"notification","from_session":"jcode",
            "notification_type":{"kind":"message","scope":"background"},"message":started}))
            .await;
        fx.event(json!({"type":"done","id":1})).await;
        let first = fx.out().await;
        if opted {
            assert_eq!(first["method"], "_jcode/background_task");
            assert_eq!(
                first["params"],
                json!({"sessionId":"parent","taskId":"bg1","status":"running","kind":"command","label":"shell: sleep probe"})
            );
            assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
        } else {
            assert_eq!(first["method"], "session/update");
            assert_eq!(
                first["params"]["update"]["sessionUpdate"],
                "agent_message_chunk"
            );
            assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
        }
    }
}

fn notification(message: String) -> ServerEvent {
    ServerEvent::Notification {
        from_session: "background_task".into(),
        from_name: None,
        notification_type: NotificationType::Message {
            scope: Some("background_task".into()),
            channel: None,
            tldr: None,
        },
        message,
    }
}

fn swarm(members: Value) -> ServerEvent {
    serde_json::from_value(json!({"type":"swarm_status","members":members})).unwrap()
}

#[test]
fn usage_windows_carry_their_own_reset_time() {
    let resets = |primary: Option<&str>, five_hour_ratio: Option<f32>| {
        let snapshot = json!({"label":"work","exhausted":false,"five_hour_ratio":five_hour_ratio,
            "five_hour_resets_at":primary,"seven_day_ratio":0.5,"seven_day_resets_at":"weekly",
            "resets_at":primary.unwrap_or("weekly")});
        let usage = account_usage(&ServerEvent::AccountUsage {
            id: 1,
            anthropic: vec![serde_json::from_value(snapshot).unwrap()],
            openai: Vec::new(),
            recoveries: Vec::new(),
            cli_accounts: Vec::new(),
        })
        .unwrap();
        let windows = usage["accounts"][0]["windows"].as_array().unwrap();
        json!(windows.iter().map(|w| &w["resetsAt"]).collect::<Vec<_>>())
    };
    assert_eq!(resets(Some("5h"), Some(0.5)), json!(["5h", "weekly"]));
    assert_eq!(resets(None, Some(0.5)), json!([null, "weekly"]));
    assert_eq!(resets(None, None), json!(["weekly"]));
}

#[test]
fn account_usage_maps_to_usage_windows() {
    let snapshot = AccountUsageSnapshot {
        additional_windows: vec![crate::protocol::AccountUsageWindow {
            label: "Opus / month".into(),
            usage_ratio: 0.61,
            resets_at: Some("2099-01-01T00:00:00Z".into()),
        }],
        label: "work".into(),
        email: Some("me@example.com".into()),
        exhausted: false,
        primary_label: None,
        five_hour_ratio: Some(0.35),
        secondary_label: Some("7d".into()),
        seven_day_ratio: Some(0.125),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        resets_at: Some("2099-01-01T05:00:00Z".into()),
        error: None,
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    };
    let usage = account_usage(&ServerEvent::AccountUsage {
        id: 1,
        anthropic: vec![snapshot],
        openai: Vec::new(),
        recoveries: Vec::new(),
        cli_accounts: vec![jcode_provider_core::cli_usage::CliAccountUsage {
            instance_id: "default".into(),
            provider: "anthropic".into(),
            label: "Claude Code".into(),
            exhausted: false,
            checked_at: "2099-01-01T00:00:00Z".into(),
            windows: vec![jcode_provider_core::cli_usage::CliUsageWindow {
                id: "five_hour".into(),
                kind: "session".into(),
                label: "5h".into(),
                used_percent: 79.0,
                resets_at: Some("2099-01-01T05:00:00Z".into()),
                window_duration_mins: Some(300),
            }],
        }],
    })
    .unwrap();
    assert!(usage["checkedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        usage["accounts"],
        json!([{"provider":"anthropic","label":"work","email":"me@example.com","exhausted":false,
            "error":null,"windows":[
                {"id":"primary","kind":"session","windowDurationMins":300,"label":"5h",
                    "usedPercent":35.0,"resetsAt":"2099-01-01T05:00:00Z"},
                {"id":"secondary","kind":"weekly","windowDurationMins":10080,"label":"7d",
                    "usedPercent":12.5},
                {"id":"Opus / month","kind":"monthly","label":"Opus / month","usedPercent":61.0,
                    "resetsAt":"2099-01-01T00:00:00Z"}]},
            {"instanceId":"default","provider":"anthropic","label":"Claude Code","exhausted":false,
                "checkedAt":"2099-01-01T00:00:00Z","windows":[
                {"id":"five_hour","kind":"session","label":"5h","usedPercent":79.0,
                    "resetsAt":"2099-01-01T05:00:00Z","windowDurationMins":300}]}])
    );
    assert!(account_usage(&ServerEvent::Done { id: 1 }).is_none());
}

#[path = "jcode_ext_idle_tests.rs"]
mod idle;
#[path = "jcode_ext_subagent_tests.rs"]
mod subagents;

#[tokio::test]
async fn a_prompt_routes_approvals_only_while_it_runs() {
    let mut fx = Fixture::new(&[]).await;
    fx.prompt().await;
    // On before the turn starts, so its approvals reach this client.
    assert!(matches!(
        fx.raw_request().await,
        Request::SetToolApproval {
            id: 0,
            full_access: false,
            checks_access: false,
            enabled: true
        }
    ));
    assert!(matches!(
        fx.raw_request().await,
        Request::Message { id: 1, .. }
    ));
    fx.event(json!({"type":"done","id":1})).await;
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
    // Off once it ends: later turns (wakes, schedules, other clients) use the
    // session's own policy and never wait on a client with nobody to ask.
    assert!(matches!(
        fx.raw_request().await,
        Request::SetToolApproval {
            id: 0,
            full_access: false,
            checks_access: true,
            enabled: false
        }
    ));
}
