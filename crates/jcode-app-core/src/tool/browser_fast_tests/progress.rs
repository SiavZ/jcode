// Purpose: Exercise delayed navigation, disconnects, cancellation, retained context and low-confidence exploration.
// Invariants: Assert that uncertain side effects are never replayed and sensitive results never reach another decision.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_fast_tests/progress.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/evidence.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/scope.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_actions.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

struct PendingDecision;
#[async_trait]
impl DecisionTransport for PendingDecision {
    fn model(&self) -> &str {
        "pending"
    }
    async fn decide(&self, _: &DecisionRequest) -> Result<Decision> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn decision_timeout_is_structured_handback() {
    let browser = MockBrowser::new(vec![page("same")]);
    let mut input = input();
    input.timeout_ms = Some(1);
    let output = run(&browser, &PendingDecision, &input, &ctx())
        .await
        .unwrap();
    let value = output.metadata.unwrap();
    assert_eq!(value["status"], "hand_back");
    assert!(value["reason"].as_str().unwrap().contains("timed out"));
    assert!(!value["reason"].as_str().unwrap().contains("in-flight"));
    assert_eq!(*browser.calls.lock().unwrap(), vec!["status", "eval"]);
}

#[tokio::test]
async fn cancelled_handoff_never_starts_browser_work() {
    let browser = MockBrowser::new(vec![]);
    let mut ctx = ctx();
    let signal = crate::agent::InterruptSignal::new();
    signal.fire();
    ctx.graceful_shutdown_signal = Some(signal);
    let value = run(&browser, &PendingDecision, &input(), &ctx)
        .await
        .unwrap()
        .metadata
        .unwrap();
    assert_eq!(value["status"], "hand_back");
    assert!(value["reason"].as_str().unwrap().contains("cancelled"));
    assert!(browser.calls.lock().unwrap().is_empty());
}

#[test]
fn compact_candidates_omit_unavailable_scroll_and_wait() {
    let page = json!({"ready_state":"complete","scroll":{"can_up":false,"can_down":false},"elements":[{"tag":"a","selector":"#docs","text":"  Documentation  ","aria":"Documentation","href":"https://example.test/docs"}]});
    let choices = candidates(&input(), &page).unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].label, "Click link Documentation");
    let mut scrolling = page.clone();
    scrolling["scroll"]["can_down"] = json!(true);
    let choices = candidates(&input(), &scrolling).unwrap();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[1].label, "Scroll down");
    scrolling["ready_state"] = json!("loading");
    assert!(
        candidates(&input(), &scrolling)
            .unwrap()
            .iter()
            .any(|c| c.input.action == "wait")
    );
    scrolling["ready_state"] = json!("complete");
    scrolling["elements"] = json!([]);
    assert!(
        candidates(&input(), &scrolling)
            .unwrap()
            .iter()
            .any(|c| c.input.action == "wait")
    );
}

#[test]
fn observer_filters_viewport_and_tracks_scroll_availability() {
    assert!(OBSERVE_SCRIPT.contains("r.bottom>0&&r.right>0&&r.top<innerHeight&&r.left<innerWidth"));
    assert!(OBSERVE_SCRIPT.contains("range.getClientRects()"));
    assert!(OBSERVE_SCRIPT.contains("p=p.parentElement"));
    assert!(OBSERVE_SCRIPT.contains("can_down:e.scrollTop+e.clientHeight<e.scrollHeight-1"));
    assert!(OBSERVE_SCRIPT.contains("ready_state:document.readyState"));
}

#[tokio::test]
async fn delayed_navigation_settles_before_second_model_decision() {
    let mut loading = page("Loading destination");
    loading["ready_state"] = json!("loading");
    let mut after = page("Destination ready");
    after["ready_state"] = json!("complete");
    let mut before = page("before");
    before["ready_state"] = json!("complete");
    before["elements"] = json!([{"tag":"a","text":"Documentation","selector":"#docs","href":"https://example.test/docs"}]);
    after["url"] = json!("https://example.test/docs");
    let browser = MockBrowser::new(vec![
        before.clone(),
        before.clone(),
        before.clone(),
        before.clone(),
        loading,
        after.clone(),
        after.clone(),
    ]);
    let transport = MockTransport::new(&[("a0", 0.99), ("done", 0.99)]);
    let value = result(&browser, &transport, &input()).await;
    assert_eq!(value["status"], "done");
    let seen = transport.observed.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1]["page"]["text"], "Destination ready");
}

#[tokio::test]
async fn settling_loading_page_times_out_without_model_retry() {
    let mut loading = page("Loading");
    loading["ready_state"] = json!("loading");
    let browser = MockBrowser::new(vec![loading]);
    let observe = scoped(
        BrowserInput {
            action: "eval".into(),
            script: Some(OBSERVE_SCRIPT.into()),
            ..Default::default()
        },
        &input(),
    )
    .unwrap();
    let error = settle_after_action(
        &browser,
        &observe,
        &ctx(),
        Duration::from_secs(1),
        tokio::time::Instant::now() + Duration::from_millis(180),
        &page("before"),
        false,
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("timed out") || error.to_string().contains("did not settle")
    );
}

#[test]
fn rolling_action_results_keep_newest_and_bound_history() {
    let mut trace = Vec::new();
    for index in 0..100 {
        let result = retain_result(
            json!({"output":"x".repeat(15_000),"metadata":{"index":index}}),
            &mut trace,
        );
        trace.push(json!({"step":index,"result":result}));
        let bytes: usize = trace
            .iter()
            .map(|entry| entry["result"].to_string().len())
            .sum();
        assert!(bytes <= 32_000, "{bytes}");
        let history = task_history(&trace);
        assert_eq!(
            history.last().unwrap()["result"]["metadata"]["index"],
            index
        );
    }
    assert!(
        trace[0]["result"]["omitted"]
            .as_str()
            .unwrap()
            .contains("Do not repeat side effects")
    );
    assert_eq!(trace.last().unwrap()["result"]["metadata"]["index"], 99);
}

#[tokio::test]
async fn entire_task_keeps_context_and_results_across_three_actions() {
    let browser = MockBrowser::new(vec![
        page("start"),
        page("start"),
        page("first"),
        page("first"),
        page("first"),
        page("second"),
        page("second"),
        page("second"),
        page("finished"),
    ]);
    let transport = MockTransport::new(&[("a0", 0.99), ("a0", 0.99), ("a0", 0.99), ("done", 0.99)]);
    let mut input = input();
    input.context = Some("Collect all three sections, not just the first page.".into());
    let value = result(&browser, &transport, &input).await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"].as_array().unwrap().len(), 3);
    let seen = transport.observed.lock().unwrap();
    assert_eq!(seen.len(), 4);
    for (index, state) in seen.iter().enumerate() {
        assert_eq!(state["task_context"], input.context.as_deref().unwrap());
        assert_eq!(state["action_history"].as_array().unwrap().len(), index);
        for entry in state["action_history"].as_array().unwrap() {
            assert_eq!(entry["result"]["metadata"]["ok"], true);
            assert!(entry["before"]["text"].is_string());
            assert!(entry["after"]["text"].is_string());
        }
    }
    assert_eq!(seen[3]["action_history"][0]["before"]["text"], "start");
    assert_eq!(seen[3]["page"]["text"], "finished");
    let requests = transport.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    for (index, request) in requests.iter().enumerate() {
        assert_eq!(request["goal"], input.goal.as_deref().unwrap());
        assert_eq!(request["observation"]["remaining_actions"], 40 - index);
        let options = request["options"].as_array().unwrap();
        for id in ["a0", "done", "hand_back", "script_needed", "text_needed"] {
            assert!(options.iter().any(|option| option["id"] == id));
        }
        assert!(
            options
                .iter()
                .all(|option| !option["label"].as_str().unwrap().is_empty())
        );
    }
}

#[tokio::test]
async fn unrelated_page_changes_do_not_abort_stable_target_action() {
    let mut before = page("clock: 1");
    before["elements"] = json!([{"identity":1,"tag":"button","text":"Next","selector":"#next","type":"button","form":false}]);
    let mut changed = before.clone();
    changed["text"] = json!("clock: 2");
    let browser = MockBrowser::new(vec![before, changed, page("completed")]);
    let value = result(
        &browser,
        &MockTransport::new(&[("a0", 0.99), ("done", 0.99)]),
        &input(),
    )
    .await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"][0]["action"], "click");
}

#[tokio::test]
async fn navigation_disconnect_is_observed_without_repeating_click() {
    let mut before = page("start");
    before["elements"] = json!([{"identity":1,"tag":"a","text":"Docs","selector":"#docs","href":"https://example.test/docs"}]);
    let mut after = page("completed");
    after["url"] = json!("https://example.test/docs");
    let mut browser = MockBrowser::new(vec![
        before.clone(),
        before,
        json!({"bridge_error":"Could not establish connection. Receiving end does not exist."}),
        after,
    ]);
    browser.action_error =
        Some("Could not establish connection. Receiving end does not exist.".into());
    let transport = MockTransport::new(&[("a0", 0.99), ("done", 0.99)]);
    let value = result(&browser, &transport, &input()).await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(
        browser
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| *call == "click")
            .count(),
        1
    );
    assert_eq!(
        transport.observed.lock().unwrap()[1]["action_history"][0]["result"]["metadata"]["navigation_observed"],
        true
    );
}

#[tokio::test]
async fn uncertain_exact_side_effect_is_not_replayed_or_assumed_successful() {
    let mut browser = MockBrowser::new(vec![page("start")]);
    browser.action_error = Some("Receiving end does not exist".into());
    let mut input = input();
    input.candidates.push(ExactCandidate {
        label: "Authorized send".into(),
        input: json!({"action":"click","selector":"#send","url":"https://example.test/sent"}),
    });
    let value = result(&browser, &MockTransport::new(&[("a0", 0.99)]), &input).await;
    assert_eq!(value["status"], "hand_back");
    assert_eq!(value["action_trace"][0]["status"], "uncertain");
    assert_eq!(
        browser
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| *call == "click")
            .count(),
        1
    );
}

#[tokio::test]
async fn sensitive_action_results_do_not_enter_next_decision() {
    let mut browser = MockBrowser::new(vec![page("start")]);
    browser.action_result = Some(json!({"token":"sk-test-secret"}));
    let transport = MockTransport::new(&[("a0", 0.99)]);
    let value = result(&browser, &transport, &input()).await;
    assert_eq!(value["status"], "hand_back");
    assert!(!value.to_string().contains("sk-test-secret"));
    assert_eq!(transport.observed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn low_confidence_help_still_reports_missing_capability() {
    let browser = MockBrowser::new(vec![page("needs text")]);
    let value = result(
        &browser,
        &MockTransport::new(&[("text_needed", 0.4)]),
        &input(),
    )
    .await;
    assert_eq!(value["status"], "hand_back");
    assert_eq!(value["requested_help"], "text");
    assert!(value["action_trace"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn low_confidence_scrolling_gathers_evidence_without_parent_intervention() {
    let browser = MockBrowser::new(vec![page("before"), page("before"), page("complete")]);
    let value = result(
        &browser,
        &MockTransport::new(&[("a0", 0.34), ("done", 0.99)]),
        &input(),
    )
    .await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"][0]["action"], "scroll");
    assert_eq!(value["action_trace"][0]["confidence"], 0.34);
}

#[tokio::test]
async fn uncertain_click_is_reconsidered_after_safe_exploration() {
    let mut before = page("before");
    before["elements"] =
        json!([{"tag":"button","text":"Next","type":"button","form":false,"selector":"#next"}]);
    let browser = MockBrowser::new(vec![
        before.clone(),
        before.clone(),
        before,
        page("complete"),
    ]);
    let transport = MockTransport::new(&[("a0", 0.4), ("a0", 0.4), ("done", 0.99)]);
    let value = result(&browser, &transport, &input()).await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"].as_array().unwrap().len(), 1);
    assert_eq!(value["action_trace"][0]["action"], "scroll");
    assert!(!browser.calls.lock().unwrap().contains(&"click".into()));
    assert!(
        transport.observed.lock().unwrap()[1]["controller_note"]
            .as_str()
            .unwrap()
            .contains("No interaction was executed")
    );
}

#[tokio::test]
async fn low_confidence_exact_scroll_and_completion_still_hand_back() {
    let mut input = input();
    input.candidates.push(ExactCandidate {
        label: "Caller scroll".into(),
        input: json!({"action":"scroll","y":600}),
    });
    for choice in ["a0", "done"] {
        let mut before = page("before");
        before["elements"] =
            json!([{"tag":"button","text":"Next","type":"button","form":false,"selector":"#next"}]);
        before["ready_state"] = json!("complete");
        before["scroll"] = json!({"can_down":false,"can_up":false});
        let browser = MockBrowser::new(vec![before]);
        let value = result(&browser, &MockTransport::new(&[(choice, 0.34)]), &input).await;
        assert_eq!(value["status"], "hand_back");
        assert!(value["reason"].as_str().unwrap().contains("Low confidence"));
        assert!(value["action_trace"].as_array().unwrap().is_empty());
    }
}

#[test]
fn structured_credentials_are_redacted_even_in_encoded_results() {
    let mut result = json!({"metadata":{"password":"opaque-password","access_token":"opaque-token"},"output":"{\"password\":\"encoded-secret\"}"});
    assert!(redact_credentials(&mut result));
    for secret in ["opaque-password", "opaque-token", "encoded-secret"] {
        assert!(!result.to_string().contains(secret));
    }
}

#[test]
fn wait_is_valid_but_same_url_reloaded_document_is_not() {
    let before = page("same");
    let choices = candidates(&input(), &before).unwrap();
    let wait = choices
        .iter()
        .find(|choice| choice.input.action == "wait")
        .unwrap();
    assert!(action_still_valid(wait, &before, &before));
    let mut reloaded = before.clone();
    reloaded["document_id"] = json!("new-document");
    assert!(!action_still_valid(wait, &before, &reloaded));
}

#[tokio::test]
async fn distinct_successful_actions_on_unchanged_page_do_not_stall() {
    let browser = MockBrowser::new(vec![page("form values intentionally excluded")]);
    let mut input = input();
    for index in 0..4 {
        input.candidates.push(ExactCandidate {
            label: format!("Fill authorized field {index}"),
            input: json!({"action":"type","selector":format!("#field-{index}"),"text":"test"}),
        });
    }
    let value = result(
        &browser,
        &MockTransport::new(&[
            ("a0", 0.99),
            ("a0", 0.99),
            ("a0", 0.99),
            ("a0", 0.99),
            ("done", 0.99),
        ]),
        &input,
    )
    .await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"].as_array().unwrap().len(), 4);
}
