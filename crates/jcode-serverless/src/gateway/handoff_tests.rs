// Purpose: Test takeover, legacy handoff and drain timing between two gateways, and hold the shared fixture.
// Invariants: Only the recorded turn can be superseded and a handoff keeps its original policy and tool state.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/handoff_tests.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/handoff_tests/response_usage.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;
use serde_json::json;
use tokio::sync::Notify;

#[path = "handoff_tests/response_usage.rs"]
mod response_usage;

struct Fixture {
    root: tempfile::TempDir,
    gateway: ServerlessGateway,
    client: reqwest::Client,
    grant: SecretString,
    store: crate::TenantStore,
    finish_round: Arc<Notify>,
}

const SNAPSHOT: &str = "handoffs/session.json";

fn measured_usage(prompt: &str, resumed: bool) -> TurnUsage {
    let response_usage = match prompt {
        "missing final counters" if resumed => None,
        "empty" => Some(ResponseUsage {
            input_includes_cache: Some(false),
            ..Default::default()
        }),
        _ => Some(ResponseUsage {
            input_tokens: Some(if resumed { 7 } else { 31 }),
            output_tokens: Some(0),
            cache_read_input_tokens: Some(3),
            input_includes_cache: Some(true),
            ..Default::default()
        }),
    };
    TurnUsage {
        response_usage,
        model: if prompt == "invalid model" {
            "bad\nmodel"
        } else {
            "native"
        }
        .into(),
        tokens: Some(100),
        input_tokens: Some(80),
        output_tokens: Some(20),
        api_cost_usd: Some(0.25),
        execution_env: Some("private".into()),
        execution_env_local: Some(false),
    }
}

impl Fixture {
    async fn new(ttl: u64) -> Self {
        let root = tempfile::tempdir().unwrap();
        let tenant = TenantId::remote("rolling").unwrap();
        let signer = TenantGrantSigner::new(SecretString::new("test-key"));
        let grant = signer.issue(&tenant, "openai", ttl);
        let store = crate::TenantStore::for_tenant(root.path(), tenant).unwrap();
        let finish_round = Arc::new(Notify::new());
        let gate = finish_round.clone();
        let executor: TurnExecutor = Arc::new(move |_, _, request| {
            let gate = gate.clone();
            Box::pin(async move {
                let context = request.context.unwrap();
                let resume = take_resume();
                let usage = measured_usage(&request.prompt, resume.is_some());
                let response = if let Some(state) = resume {
                    assert_eq!(state, json!({"completed": 1}));
                    if request.prompt == "missing after handoff" {
                        assert!(LiveVaultSync::capture().request());
                        return Err(VaultRouteError::Missing.into());
                    }
                    format!(
                        "resumed:{}:{}",
                        context.feedback_enabled, context.retry_recoverable_rate_limits
                    )
                } else {
                    tokio::time::timeout(Duration::from_secs(5), gate.notified())
                        .await
                        .unwrap();
                    assert_eq!(requested(), yield_state(json!({"completed": 1})));
                    "finished here".into()
                };
                Ok(TurnResult {
                    response,
                    usage: Some(usage),
                    served_account: None,
                    context: None,
                })
            })
        });
        let gateway = ServerlessGateway::start_with_handlers(
            "127.0.0.1:0".parse().unwrap(),
            root.path().into(),
            "http://unused".into(),
            signer,
            GatewayHandlers {
                turn_executor: Some(executor),
                admin_token: Some(SecretString::new("drain-test")),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        Self {
            root,
            gateway,
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
            grant,
            store,
            finish_round,
        }
    }

    fn post(&self, token: Option<&str>, body: &Value) -> reqwest::RequestBuilder {
        self.post_turn("same-turn", token, body)
    }

    fn post_turn(&self, turn: &str, token: Option<&str>, body: &Value) -> reqwest::RequestBuilder {
        let path = if token.is_some() { "resume" } else { "turn" };
        let post = self
            .client
            .post(format!(
                "http://{}/v1/sessions/session/{path}",
                self.gateway.addr()
            ))
            .header(GRANT_HEADER, self.grant.expose())
            .header("x-jcode-handoff", "v1")
            .json(body);
        let post = if turn.is_empty() {
            post
        } else {
            post.header(TURN_ID_HEADER, turn)
        };
        match token {
            Some(token) => post.header("x-jcode-resume", token),
            None => post,
        }
    }

    async fn drain(&self) {
        self.client
            .post(format!("http://{}/v1/admin/drain", self.gateway.addr()))
            .header(ADMIN_TOKEN_HEADER, "drain-test")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    // The SSE headers acknowledge admission. Hold the executor at its tool
    // boundary until the switch or the result lookup has actually happened.
    async fn start_round(&self, request: &Value) -> reqwest::Response {
        self.post(None, request)
            .header(STREAM_TURN_HEADER, "1")
            .header(RESPONSE_USAGE_HEADER, "1")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
    }

    fn read(&self, turn: &str, endpoint: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!(
                "http://{}/v1/sessions/session/turns/{turn}/{endpoint}",
                self.gateway.addr()
            ))
            .header(GRANT_HEADER, self.grant.expose())
    }

    async fn lookup(&self, turn: &str, endpoint: &str) -> reqwest::Response {
        self.read(turn, endpoint).send().await.unwrap()
    }

    async fn drain_during_round(&self, request: &Value) -> Value {
        let stream = self.start_round(request).await;
        self.drain().await;
        assert_eq!(self.lookup("other-turn", "result").await.status(), 404);
        assert_eq!(self.lookup("same-turn", "progress").await.status(), 200);
        self.finish_round.notify_one();
        terminal_body(stream).await
    }
}

async fn terminal_body(stream: reqwest::Response) -> Value {
    let wire = stream.text().await.unwrap();
    let mut data = wire.lines().filter_map(|l| l.strip_prefix("data: "));
    let event: Value = serde_json::from_str(data.next_back().unwrap()).unwrap();
    assert!(data.all(|line| !line.contains("response_usage")));
    assert_eq!(event["type"], "end");
    serde_json::from_str(event["body"].as_str().unwrap()).unwrap()
}

async fn response_json(request: reqwest::RequestBuilder) -> Value {
    request
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn native_request() -> Value {
    json!({"prompt":"continue", "provider":"openai", "context":{
        "feedback_enabled":true, "retry_recoverable_rate_limits":true,
        "submitting_client_env":"laptop", "route":{"model":"original"},
        "history":[{"role":"user","content":[{"type":"text","text":"prior"}]}]
    }})
}

#[tokio::test]
async fn another_window_cannot_supersede_a_live_turn_by_default() {
    let f = Fixture::new(600).await;
    let body = native_request();
    let id = uuid::Uuid::new_v4().to_string();
    let first = f
        .post_turn(&id, None, &body)
        .header(STREAM_TURN_HEADER, "1")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for stale in [
        None,
        Some("1"),
        Some(uuid::Uuid::new_v4().to_string().as_str()),
    ] {
        let mut post = f.post_turn("other-window", None, &body);
        if let Some(stale) = stale {
            post = post.header(SUPERSEDE_STALE_TURN_HEADER, stale);
        }
        let response = post.header(STREAM_TURN_HEADER, "1").send().await.unwrap();
        assert_eq!(response.status(), 409);
        assert_eq!(
            response.text().await.unwrap(),
            "session already has an active turn"
        );
    }
    f.finish_round.notify_one();
    let wire = first.text().await.unwrap();
    assert!(wire.contains("finished here"), "{wire}");
    assert!(!wire.contains("cancelled"));
}

#[tokio::test]
async fn a_restarted_owner_can_supersede_only_its_recorded_turn() {
    let f = Fixture::new(600).await;
    let body = native_request();
    let id = uuid::Uuid::new_v4().to_string();
    let first = f
        .post_turn(&id, None, &body)
        .header(STREAM_TURN_HEADER, "1")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let replacement = f
        .post_turn("restarted", None, &body)
        .header(STREAM_TURN_HEADER, "1")
        .header(SUPERSEDE_STALE_TURN_HEADER, &id)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(
        first
            .text()
            .await
            .unwrap()
            .contains("turn explicitly cancelled")
    );
    f.finish_round.notify_one();
    assert!(replacement.text().await.unwrap().contains("finished here"));
}

#[tokio::test]
async fn legacy_handoff_keeps_original_policy_and_tool_state() {
    let f = Fixture::new(600).await;
    let request = native_request();
    // Older executors ignored the client's two opt-ins when decoding /turn.
    let mut saved = request.clone();
    let context = saved["context"].as_object_mut().unwrap();
    context.remove("feedback_enabled");
    context.remove("retry_recoverable_rate_limits");
    let pending = json!({"tenant":"rolling", "session":"session", "turn":"same-turn",
        "token":"receipt", "expires":now_unix_s()+120, "request":saved, "state":{"completed":1}});
    f.store
        .replace_scoped(SNAPSHOT, &serde_json::to_vec(&pending).unwrap())
        .unwrap();
    let resume = |body: &Value| f.post(Some("receipt"), body).send();
    for (key, value) in [
        ("submitting_client_env", json!("other")),
        ("allow_account_failover", json!(true)),
        ("route", json!({"model":"different"})),
        ("history", json!([])),
        ("worker_handles_tools", json!(true)),
    ] {
        let mut changed = request.clone();
        changed["context"][key] = value;
        assert_eq!(resume(&changed).await.unwrap().status(), 409, "{key}");
    }
    let response = resume(&request).await.unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    assert_eq!(
        response.json::<Value>().await.unwrap()["response"],
        "resumed:false:false"
    );
    assert_eq!(resume(&request).await.unwrap().status(), 409);
}

#[tokio::test]
async fn handoff_binds_even_fields_the_draining_gateway_did_not_decode() {
    let f = Fixture::new(600).await;
    let mut original = native_request();
    original["context"]["future_policy"] = json!(true);
    let first = f.drain_during_round(&original).await;
    let receipt = first["handoff"].as_str().unwrap();
    let resume = |body: &Value| f.post(Some(receipt), body).send();
    let mut changed = original.clone();
    changed["context"]["feedback_enabled"] = json!(false);
    assert_eq!(resume(&changed).await.unwrap().status(), 409);
    assert_eq!(resume(&native_request()).await.unwrap().status(), 409);
    let result = resume(&original)
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result["response"], "resumed:true:true");
    assert_eq!(resume(&original).await.unwrap().status(), 409);
}

#[tokio::test]
async fn first_inference_after_handoff_cannot_become_a_fresh_vault_retry() {
    let f = Fixture::new(600).await;
    let mut request = native_request();
    request["prompt"] = json!("missing after handoff");
    let first = f.drain_during_round(&request).await;
    let receipt = first["handoff"].as_str().unwrap();
    let response = f.post(Some(receipt), &request).send().await.unwrap();
    assert_eq!(response.status(), 409);
    let body = response.text().await.unwrap();
    assert!(body.contains(HOSTED_NO_REPLAY));
    assert!(body.ends_with(&VaultRouteError::Missing.to_string()));
    assert!(f.store.read_optional(SNAPSHOT).unwrap().is_none());
    assert_eq!(
        f.post(Some(receipt), &request)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
}

#[tokio::test]
async fn handoff_defers_when_client_grant_cannot_cover_reconnect() {
    let f = Fixture::new(60).await;
    let result = f.drain_during_round(&native_request()).await;
    assert_eq!(result["response"], "finished here");
    assert!(f.store.read_optional(SNAPSHOT).unwrap().is_none());
}

#[tokio::test]
async fn new_turn_on_draining_fallback_does_not_handoff_to_itself() {
    let f = Fixture::new(600).await;
    f.drain().await;
    f.finish_round.notify_one();
    let response = f.post(None, &native_request()).send().await.unwrap();
    assert_eq!(
        response.json::<Value>().await.unwrap()["response"],
        "finished here"
    );
    assert!(f.store.read_optional(SNAPSHOT).unwrap().is_none());
}

#[tokio::test]
async fn recovery_poll_before_tool_boundary_finishes_without_stranding_a_receipt() {
    let f = Fixture::new(600).await;
    let stream = f.start_round(&native_request()).await;
    f.drain().await;
    let pending = f
        .read("same-turn", "result")
        .header(RESPONSE_USAGE_HEADER, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(pending.status(), 202);
    let pending = pending.text().await.unwrap();
    assert!(!pending.contains("handoff") && !pending.contains("response_usage"));
    f.finish_round.notify_one();
    let finished = terminal_body(stream).await;
    assert_eq!(finished["response_usage"]["input_tokens"], 31);
    let result = f.lookup("same-turn", "result").await;
    assert_eq!(result.status(), 200);
    assert_eq!(
        result.json::<Value>().await.unwrap()["response"],
        "finished here"
    );
    assert!(f.store.read_optional(SNAPSHOT).unwrap().is_none());
}
