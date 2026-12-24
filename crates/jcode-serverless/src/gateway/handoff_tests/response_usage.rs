// Purpose: Test when a turn receipt carries response usage, also across a handoff.
// Invariants: Usage is sent only on request, and usage from before a handoff is never replayed.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/handoff_tests/response_usage.rs
// ├── crates/jcode-serverless/src/gateway/handoff_tests.rs
// ├── crates/jcode-serverless/src/gateway/response_usage.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

const TRANSCRIPT: &str = "sessions/session.json";

#[tokio::test]
async fn response_usage_opt_in_is_per_request_and_independent_of_serving_model() {
    let f = Fixture::new(600).await;
    let mut request = native_request();
    request["response_usage"] = json!({"input_tokens": 999});
    f.finish_round.notify_one();
    let post = response_json(f.post(None, &request)).await;
    assert_eq!(
        post,
        json!({
            "session_id":"session", "tenant_id":"rolling", "turn_count":1,
            "response":"finished here", "served_account":null, "served_model":"native"
        })
    );
    let usage = json!({"input_tokens":31, "output_tokens":0,
        "cache_read_input_tokens":3, "input_includes_cache":true});
    let saved = f.store.read_scoped(TRANSCRIPT).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&saved).unwrap()["last_response_usage"],
        usage
    );
    let result = || f.read("same-turn", "result");
    let legacy = json!({"session_id":"session", "turn_id":"same-turn",
        "served_account":null, "response":"finished here"});
    assert_eq!(response_json(result()).await, legacy);
    assert_eq!(
        response_json(result().header(RESPONSE_USAGE_HEADER, "true")).await,
        legacy
    );
    let mut expected = legacy.clone();
    expected["served_model"] = json!("native");
    assert_eq!(
        response_json(result().header(SERVING_MODEL_HEADER, "1")).await,
        expected
    );
    let mut usage_only = legacy;
    usage_only["response_usage"] = usage.clone();
    assert_eq!(
        response_json(result().header(RESPONSE_USAGE_HEADER, "1")).await,
        usage_only
    );
    expected["response_usage"] = usage;
    assert_eq!(
        response_json(
            result()
                .header(SERVING_MODEL_HEADER, "1")
                .header(RESPONSE_USAGE_HEADER, "1")
        )
        .await,
        expected
    );

    let url = format!("http://{}/v1/sessions/session", f.gateway.addr());
    let export = response_json(
        f.client
            .get(&url)
            .header(GRANT_HEADER, f.grant.expose())
            .header(RESPONSE_USAGE_HEADER, "1"),
    )
    .await;
    assert!(export.get("last_response_usage").is_none());
    assert_eq!(export["turns"][0]["response"], "finished here");
    let admin = admin_transcript_view(
        ("rolling", "session"),
        Some(saved.clone()),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(
        serde_json::from_slice::<Value>(&admin)
            .unwrap()
            .get("last_response_usage")
            .is_none()
    );
    let forge = f
        .client
        .put(&url)
        .header(GRANT_HEADER, f.grant.expose())
        .body(saved.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(forge.status(), 400);
    assert_eq!(f.store.read_scoped(TRANSCRIPT).unwrap(), saved);
}

#[tokio::test]
async fn only_identified_native_replies_with_real_counters_retain_response_usage() {
    let f = Fixture::new(600).await;
    for (id, provider, prompt, measured) in [
        ("first", "anthropic", "valid", true),
        ("next", "openai", "empty", false),
        ("bad", "openai", "invalid model", false),
        ("worker", "worker", "valid", false),
        ("", "openai", "valid", false),
    ] {
        let mut request = native_request();
        request["provider"] = json!(provider);
        request["prompt"] = json!(prompt);
        f.finish_round.notify_one();
        let body = response_json(
            f.post_turn(id, None, &request)
                .header(RESPONSE_USAGE_HEADER, "1"),
        )
        .await;
        let saved: Value =
            serde_json::from_slice(&f.store.read_scoped(TRANSCRIPT).unwrap()).unwrap();
        assert_eq!(body.get("response_usage").is_some(), measured, "{id}");
        assert_eq!(body.get("response_usage"), saved.get("last_response_usage"));
        assert!(body.get("usage").is_none());
        if id != "first" {
            assert_eq!(f.lookup("first", "result").await.status(), 404);
        }
    }
}

#[tokio::test]
async fn handoff_merges_totals_but_never_replays_earlier_response_usage() {
    for measured in [true, false] {
        let f = Fixture::new(600).await;
        let mut request = native_request();
        if !measured {
            request["prompt"] = json!("missing final counters");
        }
        let first = f.drain_during_round(&request).await;
        let token = first["handoff"].as_str().unwrap();
        assert_eq!(first, json!({"handoff": token}));
        let snapshot: Value =
            serde_json::from_slice(&f.store.read_scoped(SNAPSHOT).unwrap()).unwrap();
        assert_eq!(snapshot["usage"]["tokens"], 100);
        assert!(snapshot["usage"].get("response_usage").is_none());
        let last = response_json(
            f.post(Some(token), &request)
                .header(RESPONSE_USAGE_HEADER, "1"),
        )
        .await;
        let recovered = response_json(
            f.read("same-turn", "result")
                .header(RESPONSE_USAGE_HEADER, "1"),
        )
        .await;
        let expected = measured.then(|| {
            json!({"input_tokens":7, "output_tokens":0,
            "cache_read_input_tokens":3, "input_includes_cache":true})
        });
        assert_eq!(last.get("response_usage"), expected.as_ref());
        assert_eq!(recovered.get("response_usage"), expected.as_ref());
        let rows = session_usage::UsageRecords::load(f.root.path()).snapshot(true);
        assert_eq!(
            (rows[0].tokens, rows[0].input_tokens, rows[0].output_tokens),
            (Some(200), Some(160), Some(40))
        );
        assert_eq!(rows[0].api_cost_usd, Some(0.5));
    }
}
