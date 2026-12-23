// Purpose: Model queued page observations and transport choices to exercise handoff budgets, readiness and failure recovery.
// Invariants: Record every browser call and decision. Invalid or uncertain choices must hand back without dispatch.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_fast_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/scope.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_actions.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_observation_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/candidates.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/progress.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/reconnect_timeout.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser_fast_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_observation_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/candidates.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests/progress.rs
// └── crates/jcode-app-core/src/tool/browser_fast_tests/reconnect_timeout.rs
use super::browser_fast_actions::risky;
use super::browser_jev::Decision;
use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

struct MockBrowser {
    observations: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<String>>,
    ready: bool,
    fail_action: bool,
    action_error: Option<String>,
    action_result: Option<Value>,
    expected_browser: Option<&'static str>,
}
impl MockBrowser {
    fn new(observations: Vec<Value>) -> Self {
        Self {
            observations: Mutex::new(observations.into()),
            calls: Mutex::new(Vec::new()),
            ready: true,
            fail_action: false,
            action_error: None,
            action_result: None,
            expected_browser: None,
        }
    }
}
#[async_trait]
impl BrowserProvider for MockBrowser {
    fn id(&self) -> &'static str {
        "mock"
    }
    fn supported_browsers(&self) -> &'static [&'static str] {
        &["auto"]
    }
    async fn status(&self, _: &ToolContext) -> Result<ToolOutput> {
        assert!(
            self.expected_browser.is_none(),
            "readiness lost browser scope"
        );
        self.calls.lock().unwrap().push("status".into());
        Ok(ToolOutput::new("").with_metadata(json!({"ready":self.ready})))
    }
    async fn status_for(&self, browser: Option<&str>, ctx: &ToolContext) -> Result<ToolOutput> {
        if let Some(expected) = self.expected_browser {
            assert_eq!(browser, Some(expected), "readiness changed browser");
            self.calls.lock().unwrap().push("status".into());
            return Ok(ToolOutput::new("").with_metadata(json!({"ready":self.ready})));
        }
        self.status(ctx).await
    }
    async fn setup(&self) -> Result<ToolOutput> {
        panic!("must not setup")
    }
    async fn ensure_ready(&self) -> Result<Option<String>> {
        panic!("must not implicitly launch/setup")
    }
    async fn execute(
        &self,
        action: &str,
        input: &BrowserInput,
        _: &ToolContext,
    ) -> Result<ToolOutput> {
        assert_eq!(input.tab_id, Some(7));
        assert_eq!(input.frame_id, Some(0));
        assert_eq!(input.all_frames, Some(false));
        if let Some(expected) = self.expected_browser {
            assert_eq!(
                input.browser.as_deref(),
                Some(expected),
                "{action} changed browser"
            );
        }
        self.calls.lock().unwrap().push(action.into());
        if action == "list_tabs" && self.expected_browser.is_some() {
            return Ok(ToolOutput::new("").with_metadata(json!({
                "windows": [{"windowId":9,"tabs":[{"tabId":7}]}]
            })));
        }
        if action == "eval" && input.script.as_deref() == Some(OBSERVE_SCRIPT) {
            let value = {
                let mut values = self.observations.lock().unwrap();
                if values.len() > 1 {
                    values.pop_front().unwrap()
                } else {
                    values.front().unwrap().clone()
                }
            };
            if value["bridge_pending"] == true {
                return std::future::pending().await;
            }
            if let Some(error) = value["bridge_error"].as_str() {
                anyhow::bail!("{error}");
            }
            return Ok(ToolOutput::new("").with_metadata(json!({"result":value})));
        }
        if let Some(error) = &self.action_error {
            anyhow::bail!("{error}");
        }
        if self.fail_action {
            anyhow::bail!("mock failure");
        }
        Ok(ToolOutput::new("")
            .with_metadata(self.action_result.clone().unwrap_or(json!({"ok":true}))))
    }
}
struct MockTransport {
    decisions: Mutex<VecDeque<Decision>>,
    observed: Mutex<Vec<Value>>,
    requests: Mutex<Vec<Value>>,
}
impl MockTransport {
    fn new(choices: &[(&str, f64)]) -> Self {
        Self {
            decisions: Mutex::new(
                choices
                    .iter()
                    .map(|(choice, confidence)| Decision {
                        choice: (*choice).into(),
                        confidence: *confidence,
                        reason: "mock decision".into(),
                    })
                    .collect(),
            ),
            observed: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        }
    }
}
#[async_trait]
impl DecisionTransport for MockTransport {
    fn model(&self) -> &str {
        "mock/jev"
    }
    async fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        assert!(request.options.len() <= MAX_OPTIONS);
        self.requests
            .lock()
            .unwrap()
            .push(serde_json::to_value(request).unwrap());
        self.observed
            .lock()
            .unwrap()
            .push(request.observation.clone());
        self.decisions
            .lock()
            .unwrap()
            .pop_front()
            .context("Unexpected decision call")
    }
}
fn ctx() -> ToolContext {
    ToolContext {
        session_id: "browser-test".into(),
        message_id: "m".into(),
        tool_call_id: "t".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: super::super::super::ToolExecutionMode::Direct,
    }
}
fn input() -> BrowserInput {
    BrowserInput {
        action: "handoff".into(),
        goal: Some("Inspect the page".into()),
        tab_id: Some(7),
        ..Default::default()
    }
}
fn page(text: &str) -> Value {
    json!({"url":"https://example.test/","title":"Test","text":text,"sensitive":false,"elements":[]})
}
async fn result(browser: &MockBrowser, transport: &MockTransport, input: &BrowserInput) -> Value {
    run(browser, transport, input, &ctx())
        .await
        .unwrap()
        .metadata
        .unwrap()
}

#[tokio::test]
async fn observes_before_done_and_after_each_action() {
    let browser = MockBrowser::new(vec![page("before"), page("before"), page("after")]);
    let transport = MockTransport::new(&[("a0", 0.99), ("done", 0.95)]);
    let result = result(&browser, &transport, &input()).await;
    assert_eq!(result["status"], "done");
    assert_eq!(result["model"], "mock/jev");
    assert_eq!(result["final_observation"]["text"], "after");
    assert_eq!(result["action_trace"][0]["status"], "executed");
    assert_eq!(
        *browser.calls.lock().unwrap(),
        vec!["status", "eval", "eval", "scroll", "eval", "eval", "eval"]
    );
    assert_eq!(transport.observed.lock().unwrap().len(), 2);
}
#[tokio::test]
async fn invalid_or_uncertain_decisions_never_execute() {
    for (choice, probability, reason) in [
        ("a0", 0.79, "Low confidence"),
        ("a0", f64::NAN, "Invalid decision"),
        ("a0", 1.01, "Invalid decision"),
        ("a999", 0.99, "unknown action"),
        ("hand_back", 0.99, "mock decision"),
    ] {
        let mut before = page("before");
        before["elements"] =
            json!([{"tag":"button","text":"Next","type":"button","form":false,"selector":"#next"}]);
        before["ready_state"] = json!("complete");
        before["scroll"] = json!({"can_down":false,"can_up":false});
        let browser = MockBrowser::new(vec![before]);
        let transport = MockTransport::new(&[(choice, probability)]);
        let result = result(&browser, &transport, &input()).await;
        assert_eq!(result["status"], "hand_back");
        assert!(
            result["reason"].as_str().unwrap().contains(reason),
            "{result}"
        );
        assert_eq!(*browser.calls.lock().unwrap(), vec!["status", "eval"]);
    }
}
#[tokio::test]
async fn budget_always_observes_last_action() {
    let browser = MockBrowser::new(vec![page("before"), page("before"), page("after")]);
    let transport = MockTransport::new(&[("a0", 0.99)]);
    let mut input = input();
    input.max_steps = Some(1);
    let result = result(&browser, &transport, &input).await;
    assert_eq!(result["status"], "hand_back");
    assert!(result["reason"].as_str().unwrap().contains("budget"));
    assert_eq!(result["final_observation"]["text"], "after");
}
#[tokio::test]
async fn stall_returns_control() {
    let browser = MockBrowser::new(vec![page("same")]);
    let transport = MockTransport::new(&[("a0", 0.99), ("a0", 0.99), ("a0", 0.99)]);
    let result = result(&browser, &transport, &input()).await;
    assert!(result["reason"].as_str().unwrap().contains("stalled"));
    assert_eq!(result["action_trace"].as_array().unwrap().len(), 3);
}
#[tokio::test]
async fn sensitive_pages_never_reach_transport() {
    let mut page = page("captcha");
    page["sensitive"] = json!(true);
    let browser = MockBrowser::new(vec![page]);
    let transport = MockTransport::new(&[]);
    let result = result(&browser, &transport, &input()).await;
    assert_eq!(result["status"], "hand_back");
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("complete a CAPTCHA")
    );
    // The main agent must know to ask the user to complete the challenge and resume.
    assert_eq!(result["requested_help"], "user_login");
    assert!(result["reason"].as_str().unwrap().contains("same tab_id"));
    assert!(transport.observed.lock().unwrap().is_empty());
}
#[tokio::test]
async fn validates_inputs_before_browser_calls() {
    for value in [
        json!({"action":"handoff","goal":"x"}),
        json!({"action":"handoff","tab_id":7}),
        json!({"action":"handoff","tab_id":7,"goal":"x","max_steps":101}),
        json!({"action":"handoff","tab_id":7,"goal":"x","max_steps":0}),
        json!({"action":"handoff","tab_id":7,"goal":"x","context":"x".repeat(12_001)}),
        json!({"action":"handoff","tab_id":7,"goal":"x","confidence_threshold":-0.1}),
    ] {
        let browser = MockBrowser::new(vec![]);
        let result = result(
            &browser,
            &MockTransport::new(&[]),
            &serde_json::from_value(value).unwrap(),
        )
        .await;
        assert_eq!(result["status"], "hand_back");
        assert!(browser.calls.lock().unwrap().is_empty());
    }
}
struct FailingDecisionTransport {
    first: Option<MockTransport>,
    error: &'static str,
}
#[async_trait]
impl DecisionTransport for FailingDecisionTransport {
    fn model(&self) -> &str {
        "typesafe/jev-1.13"
    }
    async fn decide(&self, request: &DecisionRequest) -> Result<Decision> {
        if let Some(first) = &self.first
            && !first.decisions.lock().unwrap().is_empty()
        {
            return first.decide(request).await;
        }
        anyhow::bail!(self.error)
    }
}

#[tokio::test]
async fn decision_provider_failure_requests_direct_actions_and_preserves_tab() {
    for error in [
        "Jev returned HTTP 502: selected provider is unavailable or rejected the request",
        "Jev decision request failed or timed out; check the selected provider",
        "Jev returned HTTP 403: selected provider denied access or the account is not entitled",
    ] {
        let browser = MockBrowser::new(vec![page("before")]);
        let transport = FailingDecisionTransport { first: None, error };
        let value = run(&browser, &transport, &input(), &ctx()).await.unwrap();
        let result = value.metadata.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&value.output).unwrap(),
            result
        );
        assert_eq!(result["status"], "hand_back");
        assert_eq!(result["requested_help"], "direct_actions");
        assert_eq!(result["tab_id"], 7);
        assert_eq!(result["frame_id"], 0);
        assert_eq!(result["final_observation"]["text"], "before");
        assert!(result["action_trace"].as_array().unwrap().is_empty());
        let reason = result["reason"].as_str().unwrap();
        assert!(reason.contains(error));
        assert!(reason.contains("same tab_id and frame_id"));
        assert!(reason.contains("do not replay completed actions"));
        assert!(reason.contains("Do not ask the user to sign in or switch paid providers"));
        assert!(
            browser
                .calls
                .lock()
                .unwrap()
                .iter()
                .all(|call| call == "status" || call == "eval")
        );
    }
}

#[tokio::test]
async fn decision_provider_failure_preserves_completed_action_progress() {
    let browser = MockBrowser::new(vec![page("before"), page("before"), page("after")]);
    let transport = FailingDecisionTransport {
        first: Some(MockTransport::new(&[("a0", 0.99)])),
        error: "Jev returned HTTP 502",
    };
    let value = run(&browser, &transport, &input(), &ctx())
        .await
        .unwrap()
        .metadata
        .unwrap();
    assert_eq!(value["requested_help"], "direct_actions");
    assert_eq!(value["tab_id"], 7);
    assert_eq!(value["final_observation"]["text"], "after");
    assert_eq!(value["action_trace"].as_array().unwrap().len(), 1);
    assert_ne!(value["action_trace"][0]["status"], "started");
}

struct PendingDecisionTransport(Option<crate::agent::InterruptSignal>);
#[async_trait]
impl DecisionTransport for PendingDecisionTransport {
    fn model(&self) -> &str {
        "mock/jev"
    }
    async fn decide(&self, _: &DecisionRequest) -> Result<Decision> {
        if let Some(signal) = &self.0 {
            signal.fire();
        }
        std::future::pending().await
    }
}

#[tokio::test]
async fn decision_timeout_recovers_but_shutdown_does_not_request_more_actions() {
    for cancelled in [false, true] {
        let browser = MockBrowser::new(vec![page("before")]);
        let mut context = ctx();
        let signal = crate::agent::InterruptSignal::new();
        if cancelled {
            context.graceful_shutdown_signal = Some(signal.clone());
        }
        let transport = PendingDecisionTransport(cancelled.then_some(signal));
        let mut args = input();
        args.timeout_ms = Some(10);
        let value = run(&browser, &transport, &args, &context)
            .await
            .unwrap()
            .metadata
            .unwrap();
        assert_eq!(value["status"], "hand_back");
        assert_eq!(value["tab_id"], 7);
        assert_eq!(
            value["requested_help"],
            if cancelled {
                "uncertain"
            } else {
                "direct_actions"
            }
        );
        assert!(value["reason"].as_str().unwrap().contains(if cancelled {
            "cancelled"
        } else {
            "timed out"
        }));
    }
}

#[tokio::test]
async fn browser_errors_and_not_ready_hand_back() {
    let mut browser = MockBrowser::new(vec![page("before")]);
    browser.fail_action = true;
    let value = result(&browser, &MockTransport::new(&[("a0", 0.99)]), &input()).await;
    assert_eq!(value["status"], "hand_back");
    assert!(value["reason"].as_str().unwrap().contains("mock failure"));
    assert_eq!(value["requested_help"], "uncertain");
    browser.ready = false;
    let value = result(&browser, &MockTransport::new(&[]), &input()).await;
    assert!(value["reason"].as_str().unwrap().contains("not ready"));
    assert_eq!(value["requested_help"], "uncertain");
}
#[path = "browser_fast_tests/candidates.rs"]
mod candidate_tests;
#[path = "browser_fast_tests/progress.rs"]
mod progress;
#[path = "browser_fast_tests/reconnect_timeout.rs"]
mod reconnect_timeout;

#[path = "browser_fast_observation_tests.rs"]
mod observation_reconnect;
