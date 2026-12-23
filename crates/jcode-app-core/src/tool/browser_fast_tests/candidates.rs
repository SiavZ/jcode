// Purpose: Exercise exact payloads, scope inheritance, risk filtering, credential handling and stale DOM replanning.
// Invariants: Keep mock inputs tab-local and check that consumed exact actions and duplicate clicks cannot recur.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_fast_tests/candidates.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/evidence.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/scope.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_actions.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn rejects_scope_escapes_and_recursive_actions() {
    for value in [
        json!({"action":"handoff"}),
        json!({"action":"setup"}),
        json!({"action":"new_tab"}),
        json!({"action":"click","selector":"a","tab_id":8}),
        json!({"action":"click","selector":"a","frame_id":3}),
        json!({"action":"click","selector":"a","window_id":8}),
        json!({"action":"click","selector":"a","all_frames":true}),
        json!({"action":"open","url":"https://example.test","new_tab":true}),
        json!({"action":"provider_command","provider_action":"newSession"}),
        json!({"action":"provider_command","provider_action":"click","params":{"tabId":8}}),
        json!({"action":"provider_command","provider_action":"click","params":{"target":{"tabId":8}}}),
        json!({"action":"provider_command","provider_action":"click","params":{"allFrames":true}}),
    ] {
        assert!(
            scoped(serde_json::from_value(value.clone()).unwrap(), &input()).is_err(),
            "{value}"
        );
    }
}
#[test]
fn raw_commands_get_authoritative_scope() {
    let scoped=scoped(serde_json::from_value(json!({"action":"provider_command","provider_action":"evaluate","params":{"script":"document.title"}})).unwrap(),&input()).unwrap();
    let (_, params, _) = bridge_request("provider_command", &scoped).unwrap();
    assert_eq!(params["tabId"], 7);
    assert_eq!(params["frameId"], 0);
    assert_eq!(params["allFrames"], false);
    assert_eq!(params["script"], "document.title");
}
#[test]
fn exact_payloads_support_all_tab_local_capabilities() {
    for value in [
        json!({"action":"eval","script":"document.title"}),
        json!({"action":"upload","selector":"input","path":"/fixture.txt"}),
        json!({"action":"fill_form","fields":[{"selector":"#x","value":"trusted"}]}),
        json!({"action":"select","selector":"#s","text":"v"}),
        json!({"action":"press","key":"Enter","selector":"#search"}),
        json!({"action":"click","selector":"#authorized-send"}),
    ] {
        assert!(
            scoped(serde_json::from_value(value.clone()).unwrap(), &input()).is_ok(),
            "{value}"
        );
    }
}
#[test]
fn auto_candidates_filter_risky_controls_and_use_only_supplied_text() {
    let mut input = input();
    input.text_values = vec!["trusted query".into()];
    let page = json!({"elements":[
        {"tag":"a","selector":"#safe","text":"Documentation","href":"https://example.test/docs"},
        {"tag":"a","selector":"#bad","text":"Buy now","href":"https://example.test/buy"},
        {"tag":"button","selector":"#send","text":"Send"},
        {"tag":"input","selector":"#pw","type":"password"},
        {"tag":"input","selector":"#q","type":"search"},
        {"tag":"select","selector":"#s","options":[{"text":"English","value":"en"}]}
    ]});
    let options = candidates(&input, &page).unwrap();
    assert!(
        options
            .iter()
            .any(|c| c.input.selector.as_deref() == Some("#safe"))
    );
    assert!(
        !options
            .iter()
            .any(|c| matches!(c.input.selector.as_deref(), Some("#bad" | "#send")))
    );
    let typing = options
        .iter()
        .find(|c| c.input.action == "type" && c.input.selector.as_deref() == Some("#q"))
        .unwrap();
    let password = options
        .iter()
        .find(|c| c.input.action == "type" && c.input.selector.as_deref() == Some("#pw"))
        .unwrap();
    assert_eq!(password.input.text.as_deref(), Some("trusted query"));
    assert_eq!(password.input.submit, Some(false));
    assert_eq!(typing.input.text.as_deref(), Some("trusted query"));
    assert_eq!(typing.input.submit, Some(false));
    let select = options.iter().find(|c| c.input.action == "select").unwrap();
    assert_eq!(select.input.text.as_deref(), Some("en"));
}
#[test]
fn password_workflows_are_not_blanket_blocked() {
    for label in [
        "Reset password",
        "Password",
        "OTP",
        "Verification code",
        "Security code",
    ] {
        assert!(!risky(label), "{label}");
    }
    assert!(risky("CAPTCHA"));
    assert!(risky("Pay now"));
    assert!(!OBSERVE_SCRIPT.contains("type==='password'"));
    assert!(OBSERVE_SCRIPT.contains("if(/captcha/i.test(body))sensitive=true;"));
}

#[test]
fn candidates_are_capped_below_model_limit() {
    let mut input = input();
    input.text_values = vec!["text".into(); 16];
    let page = json!({"elements":vec![json!({"tag":"input","selector":"#x","type":"text"});64]});
    assert!(candidates(&input, &page).unwrap().len() + 4 <= MAX_OPTIONS);
}
#[tokio::test]
async fn oversized_observation_is_rejected_not_truncated_json() {
    let browser = MockBrowser::new(vec![page(&"x".repeat(MAX_OBSERVATION))]);
    let value = result(&browser, &MockTransport::new(&[]), &input()).await;
    assert_eq!(value["status"], "hand_back");
    assert!(value["reason"].as_str().unwrap().contains("size limit"));
    assert!(value["final_observation"].is_null());
}
#[tokio::test]
async fn timeout_and_cancellation_drop_pending_work() {
    let error = bounded(
        &ctx(),
        Duration::from_millis(1),
        std::future::pending::<Result<()>>(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("timed out"));
    let mut ctx = ctx();
    let signal = crate::agent::InterruptSignal::new();
    signal.fire();
    ctx.graceful_shutdown_signal = Some(signal);
    let error = bounded(
        &ctx,
        Duration::from_secs(30),
        std::future::pending::<Result<()>>(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("cancelled"));
}
#[test]
fn observation_script_does_not_read_form_values() {
    assert!(!OBSERVE_SCRIPT.contains("e.value"));
    assert!(OBSERVE_SCRIPT.contains(
        "const excluded='input,textarea,select,script,style,noscript,template,[contenteditable]'"
    ));
    assert!(OBSERVE_SCRIPT.contains("!unique(css)"));
    assert!(OBSERVE_SCRIPT.contains("o.value.length<=200"));
}

#[tokio::test]
async fn stale_dom_replans_without_executing_old_target() {
    let mut before = page("before");
    before["elements"] = json!([{"identity":1,"tag":"a","text":"Docs","selector":"#docs","href":"https://example.test/docs"}]);
    let mut after = before.clone();
    after["elements"][0]["identity"] = json!(2);
    after["elements"][0]["href"] = json!("https://example.test/changed");
    let browser = MockBrowser::new(vec![before, after]);
    let transport = MockTransport::new(&[("a0", 0.99), ("done", 0.99)]);
    let value = result(&browser, &transport, &input()).await;
    assert_eq!(value["status"], "done", "{value}");
    assert!(value["action_trace"].as_array().unwrap().is_empty());
    let seen = transport.observed.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(
        seen[1]["controller_note"]
            .as_str()
            .unwrap()
            .contains("Replan")
    );
    assert!(!browser.calls.lock().unwrap().contains(&"click".into()));
}

#[tokio::test]
async fn exact_actions_execute_once_and_results_feed_next_decision() {
    let browser = MockBrowser::new(vec![page("before")]);
    let transport = MockTransport::new(&[("a0", 0.99), ("done", 0.99)]);
    let mut input = input();
    input.candidates.push(ExactCandidate {
        label: "Authorized click".into(),
        input: json!({"action":"click","selector":"#authorized"}),
    });
    let value = result(&browser, &transport, &input).await;
    assert_eq!(value["status"], "done");
    assert_eq!(value["action_trace"][0]["result"]["metadata"]["ok"], true);
    let requests = transport.observed.lock().unwrap();
    assert_eq!(requests[0]["caller_capabilities"][0]["action_id"], "a0");
    assert_eq!(
        requests[0]["caller_capabilities"][0]["source"],
        "trusted_caller"
    );
    assert!(
        requests[1]["caller_capabilities"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(requests[1]["action_history"][0]["action"], "click");
    assert_eq!(
        requests[1]["action_history"][0]["result"]["metadata"]["ok"],
        true
    );
}

#[test]
fn whole_tab_actions_cannot_escape_explicit_subframe() {
    let mut parent = input();
    parent.frame_id = Some(9);
    for value in [
        json!({"action":"open","url":"https://example.test"}),
        json!({"action":"screenshot"}),
        json!({"action":"list_frames"}),
        json!({"action":"provider_command","provider_action":"navigate","params":{"url":"https://example.test"}}),
    ] {
        assert!(
            scoped(serde_json::from_value(value).unwrap(), &parent)
                .unwrap_err()
                .to_string()
                .contains("Whole-tab")
        );
    }
}

#[test]
fn scoped_inputs_inherit_requested_browser() {
    let mut parent = input();
    parent.browser = Some("edge".into());
    let observe = scoped(
        BrowserInput {
            action: "eval".into(),
            script: Some(OBSERVE_SCRIPT.into()),
            ..Default::default()
        },
        &parent,
    )
    .unwrap();
    assert_eq!(observe.browser.as_deref(), Some("edge"));
    let click = scoped(
        serde_json::from_value(json!({"action":"click","selector":"#go"})).unwrap(),
        &parent,
    )
    .unwrap();
    assert_eq!(click.browser.as_deref(), Some("edge"));
    assert!(
        scoped(
            serde_json::from_value(json!({"action":"click","selector":"#go","browser":"firefox"}))
                .unwrap(),
            &parent,
        )
        .is_err()
    );
}

#[tokio::test]
async fn requested_browser_is_preserved_through_entire_handoff() {
    let mut browser = MockBrowser::new(vec![page("before"), page("before"), page("after")]);
    browser.expected_browser = Some("edge");
    let mut input = input();
    input.browser = Some("edge".into());
    input.window_id = Some(9);
    input.candidates.push(ExactCandidate {
        label: "Click next".into(),
        input: json!({"action":"click","selector":"#next"}),
    });
    let value = result(
        &browser,
        &MockTransport::new(&[("a0", 0.99), ("done", 0.99)]),
        &input,
    )
    .await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"][0]["action"], "click");
    assert_eq!(
        *browser.calls.lock().unwrap(),
        vec![
            "status",
            "list_tabs",
            "eval",
            "eval",
            "click",
            "eval",
            "eval",
            "eval"
        ]
    );
}

#[tokio::test]
async fn mismatched_window_is_rejected_before_observing_page() {
    let browser = MockBrowser::new(vec![]);
    let mut input = input();
    input.window_id = Some(9);
    let value = result(&browser, &MockTransport::new(&[]), &input).await;
    assert_eq!(value["status"], "hand_back");
    assert!(
        value["reason"]
            .as_str()
            .unwrap()
            .contains("requested window")
    );
    assert_eq!(*browser.calls.lock().unwrap(), vec!["status", "list_tabs"]);
}

#[test]
fn bridge_evaluate_function_body_returns_observation() {
    // Actual bridge uses `new Function(params.script)()`, not eval(expression).
    assert!(OBSERVE_SCRIPT.starts_with("return (() => {"));
    assert!(OBSERVE_SCRIPT.ends_with("})()"));
}

#[test]
fn nullable_handoff_options_do_not_break_direct_actions() {
    let input: BrowserInput =
        serde_json::from_value(json!({"action":"status","candidates":null,"text_values":null}))
            .unwrap();
    assert!(input.candidates.is_empty());
    assert!(input.text_values.is_empty());
}

#[tokio::test]
async fn credentials_in_page_never_reach_transport_or_parent() {
    for secret in [
        "sk-or-v1-fake-secret-test-only-123456",
        "Bearer fake-credential-12345",
        "https://example.test/callback?code=test-only",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.test",
    ] {
        let browser = MockBrowser::new(vec![page(secret)]);
        let transport = MockTransport::new(&[]);
        let value = result(&browser, &transport, &input()).await;
        assert_eq!(value["status"], "hand_back");
        assert!(!value.to_string().contains(secret));
        assert!(value["final_observation"]["sensitive"] == true);
        assert_eq!(value["requested_help"], "direct_actions");
        assert!(transport.observed.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn done_checks_latest_dom_and_returns_changed_observation() {
    let browser = MockBrowser::new(vec![page("completed"), page("actually failed")]);
    let value = result(&browser, &MockTransport::new(&[("done", 0.99)]), &input()).await;
    assert_eq!(value["status"], "hand_back");
    assert_eq!(value["final_observation"]["text"], "actually failed");
}

#[tokio::test]
async fn navigation_retires_old_exact_actions_but_continues_task() {
    let mut after = page("new page");
    after["url"] = json!("https://example.test/other");
    let browser = MockBrowser::new(vec![page("before"), page("before"), after]);
    let mut input = input();
    input.candidates.push(ExactCandidate {
        label: "Navigate".into(),
        input: json!({"action":"open","url":"https://example.test/other"}),
    });
    input.candidates.push(ExactCandidate {
        label: "Pending action bound to original page".into(),
        input: json!({"action":"click","selector":"#send"}),
    });
    let value = result(
        &browser,
        &MockTransport::new(&[("a0", 0.99), ("a0", 0.99), ("done", 0.99)]),
        &input,
    )
    .await;
    assert_eq!(value["status"], "done", "{value}");
    assert_eq!(value["action_trace"][0]["action"], "open");
    assert_eq!(value["action_trace"][1]["action"], "scroll");
    assert!(!browser.calls.lock().unwrap().contains(&"click".into()));
}

#[test]
fn partial_form_results_are_failures() {
    for value in [
        json!({"filled":true,"success":0,"total":1,"results":[{"selector":"#x","ok":false,"error":"missing"}]}),
        json!({"success":1,"total":2}),
        json!({"results":[{"ok":false}]}),
        json!({"error":"failed"}),
    ] {
        assert!(action_failed(&value), "{value}");
    }
    assert!(!action_failed(
        &json!({"success":2,"total":2,"results":[{"ok":true},{"ok":true}]})
    ));
}

#[test]
fn handoff_clicks_do_not_dispatch_twice() {
    let click = scoped(
        serde_json::from_value(json!({"action":"click","selector":"#next"})).unwrap(),
        &input(),
    )
    .unwrap();
    let (_, params, _) = bridge_request("click", &click).unwrap();
    assert_eq!(params["dispatchEvents"], false);
    let raw=scoped(serde_json::from_value(json!({"action":"provider_command","provider_action":"click","params":{"selector":"#next"}})).unwrap(),&input()).unwrap();
    let (_, params, _) = bridge_request("provider_command", &raw).unwrap();
    assert_eq!(params["dispatchEvents"], false);
}

#[tokio::test]
async fn requests_main_agent_script_or_text_without_executing() {
    for (choice, help) in [("script_needed", "script"), ("text_needed", "text")] {
        let browser = MockBrowser::new(vec![page("needs help")]);
        let value = result(&browser, &MockTransport::new(&[(choice, 0.99)]), &input()).await;
        assert_eq!(value["status"], "hand_back");
        assert_eq!(value["requested_help"], help);
        assert_eq!(*browser.calls.lock().unwrap(), vec!["status", "eval"]);
    }
}

#[tokio::test]
async fn exact_candidate_is_not_reoffered_after_execution() {
    let browser = MockBrowser::new(vec![page("same")]);
    let mut input = input();
    input.max_steps = Some(2);
    input.candidates.push(ExactCandidate {
        label: "Authorized one-shot".into(),
        input: json!({"action":"click","selector":"#send"}),
    });
    let value = result(
        &browser,
        &MockTransport::new(&[("a0", 0.99), ("a0", 0.99)]),
        &input,
    )
    .await;
    assert_eq!(value["action_trace"][0]["action"], "click");
    assert_eq!(value["action_trace"][1]["action"], "scroll");
    assert_eq!(
        browser
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|a| *a == "click")
            .count(),
        1
    );
}
