// Purpose: Test model intent, account pool consent and the implicit model fallback through a live gateway.
// Invariants: A spent or pinned account is never replaced without consent.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/live_routes_tests/account_selection.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn byok_gateway_onboarding_model_intent() -> Result<()> {
    use jcode_serverless::auth_proxy::GRANT_HEADER;
    use serde_json::{Value, json};

    if !isolated_gateway_test("byok_gateway_onboarding_model_intent")? {
        return Ok(());
    }
    for (model_policy, account_pool, expected) in [
        (Some(true), true, 200),
        (Some(true), false, 200),
        (Some(false), true, 400),
        (None, false, 400),
        (None, true, 409),
    ] {
        let storage = tempfile::tempdir()?;
        let rejection = json!({
            "detail": "The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT account.",
            "error": {"type":"invalid_request_error", "code":"model_not_found", "subreason":"model_not_in_accessible_catalog"}
        });
        let mut steps = vec![
            ("get /v1/vault/routing ", 200, openai_routing_response()),
            (
                "x-jcode-provider: openai\r\n",
                200,
                credential(PRIMARY_SECRET),
            ),
            (
                "sk-primary-regression-secret|model|gpt-6.1-sol",
                400,
                rejection.to_string(),
            ),
        ];
        if expected == 200 {
            steps.push((
                "sk-primary-regression-secret|model|gpt-6-luna",
                200,
                responses_sse("hello"),
            ));
        }
        let (provider, server) = openai_mock(steps).await;
        let signer = TenantGrantSigner::new(SecretString::new("onboarding-test-key"));
        let grant = signer.issue(&TenantId::remote("onboarding-test")?, "openai", 600);
        let gateway = start_agent_gateway(
            "127.0.0.1:0".parse()?,
            storage.path().to_owned(),
            provider.proxy_endpoint.clone(),
            signer,
            Arc::new(move |_, _| Ok(provider.fork())),
        )
        .await?;
        let mut context = json!({
            "route": {"model":"gpt-6.1-sol", "api_method":"openai-oauth@a"},
            "allow_account_failover": account_pool,
        });
        if let Some(enabled) = model_policy {
            context["allow_model_fallback"] = enabled.into();
        }
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(120))
            .build()?
            .post(format!(
                "http://{}/v1/sessions/new-{expected}-{account_pool}/turn",
                gateway.addr()
            ))
            .header(GRANT_HEADER, grant.expose())
            .json(&json!({"provider":"openai", "prompt":"hi", "context":context}))
            .send()
            .await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        server.await?;
        assert_eq!(
            status, expected,
            "{model_policy:?}, pool={account_pool}: {body}"
        );
        match status {
            200 => {
                let result: Value = serde_json::from_str(&body)?;
                assert_eq!(result["response"], "hello");
                assert_eq!(result["served_account"], "openai:a");
                assert_eq!(result["served_model"], "gpt-6-luna");
            }
            409 => {
                let offer = jcode_provider_core::parse_failover_prompt_message(&body).unwrap();
                assert_eq!(
                    offer.target_route.as_deref(),
                    Some("openai-oauth@a:gpt-6-luna")
                );
            }
            _ => {
                assert!(body.contains("/model"), "{body}");
                assert!(!body.contains("invalid_request_error"));
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn byok_gateway_exhausted_oauth_default_requires_pool_consent() -> Result<()> {
    use jcode_serverless::auth_proxy::GRANT_HEADER;
    use serde_json::{Value, json};

    if !isolated_gateway_test("byok_gateway_exhausted_oauth_default_requires_pool_consent")? {
        return Ok(());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    for (case, expected) in [
        ("automatic", 200),
        ("pinned", 429),
        ("disabled", 429),
        ("excluded-source", 429),
        ("excluded-target", 409),
        ("all-spent", 409),
    ] {
        let storage = tempfile::tempdir()?;
        let mut snapshot: Value = serde_json::from_str(&openai_routing_response())?;
        let routing = &mut snapshot["routing"];
        routing["failover_enabled"] = (case != "disabled").into();
        routing["routes"][0]["known_exhausted"] = true.into();
        routing["routes"][0]["auto_switch"] = (case != "excluded-source").into();
        routing["routes"][1]["known_exhausted"] = (case == "all-spent").into();
        routing["routes"][1]["auto_switch"] = (case != "excluded-target").into();
        let probe = ("get /v1/vault/routing ", 200, snapshot.to_string());
        let mut steps = vec![probe.clone()];
        if expected == 200 {
            steps.extend([
                (
                    "x-jcode-provider: openai#2\r\n",
                    200,
                    credential(ALTERNATE_SECRET),
                ),
                (
                    "sk-alternate-regression-secret|model|gpt-6.3-astra",
                    200,
                    responses_sse("ok"),
                ),
            ]);
        }
        // Keep the listener open to catch even an unsuccessful credential read.
        steps.push(probe);
        let (provider, server) = openai_mock(steps).await;
        let signer = TenantGrantSigner::new(SecretString::new("quota-test-key"));
        let grant = signer.issue(&TenantId::remote("quota-test")?, "openai", 600);
        let serving = provider.fork();
        let gateway = start_agent_gateway(
            "127.0.0.1:0".parse()?,
            storage.path().to_owned(),
            provider.proxy_endpoint.clone(),
            signer,
            Arc::new(move |_, _| Ok(serving.fork())),
        )
        .await?;
        let response = client
            .post(format!("http://{}/v1/sessions/{case}/turn", gateway.addr()))
            .header(GRANT_HEADER, grant.expose())
            .json(&json!({"provider":"openai", "prompt":"hi", "context": {
                "route": {"model":"gpt-6.3-astra", "api_method":"openai-oauth@a"},
                "allow_model_fallback": false, "allow_account_failover": case != "pinned",
                "retry_recoverable_rate_limits": true
            }}))
            .send()
            .await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        provider.fetch_routing().await?;
        server.await?;
        assert_eq!(status, expected, "{case}: {body}");
        match status {
            200 => {
                let result: Value = serde_json::from_str(&body)?;
                assert_eq!(result["served_account"], "openai:b");
                assert_eq!(result["served_model"], "gpt-6.3-astra");
                assert_eq!(result["response"], "ok");
            }
            429 => assert!(
                body.contains("selected serverless account has exhausted its usage quota"),
                "{case}: {body}"
            ),
            409 => assert!(
                body.contains("None of the accounts enabled for automatic switching are available"),
                "{case}: {body}"
            ),
            _ => unreachable!(),
        }
    }
    Ok(())
}

#[tokio::test]
async fn byok_gateway_v1_10_implicit_sol_fallback() -> Result<()> {
    use jcode_serverless::{
        auth_proxy::GRANT_HEADER,
        gateway::{CAPABILITIES_HEADER, SERVING_MODEL_HEADER, STREAM_TURN_HEADER, TURN_ID_HEADER},
    };
    use serde_json::{Value, json};

    if !isolated_gateway_test("byok_gateway_v1_10_implicit_sol_fallback")? {
        return Ok(());
    }
    let denial = json!({"error": {
        "type": "invalid_request_error", "code": "model_not_found",
        "subreason": "model_not_in_accessible_catalog"
    }});
    let quota = json!({"error": {
        "type": "usage_limit_reached", "message": "The usage limit has been reached",
        "resets_in_seconds": 3600
    }});
    for (status, reply) in [(200, responses_sse("hello")), (429, quota.to_string())] {
        let storage = tempfile::tempdir()?;
        let (provider, server) = openai_mock(vec![
            ("get /v1/vault/routing ", 200, openai_routing_response()),
            (
                "x-jcode-provider: openai\r\n",
                200,
                credential(PRIMARY_SECRET),
            ),
            (
                "sk-primary-regression-secret|model|gpt-6.1-sol",
                400,
                denial.to_string(),
            ),
            (
                "sk-primary-regression-secret|model|gpt-6-luna",
                status,
                reply,
            ),
            // Keep the mock listening until our post-turn probe. Any extra
            // model retry or credential lookup must fail the ordered script.
            ("get /v1/vault/routing ", 200, openai_routing_response()),
        ])
        .await;
        let signer = TenantGrantSigner::new(SecretString::new("implicit-test-key"));
        let grant = signer.issue(&TenantId::remote("implicit-test")?, "openai", 600);
        let serving = provider.fork();
        let gateway = start_agent_gateway(
            "127.0.0.1:0".parse()?,
            storage.path().to_owned(),
            provider.proxy_endpoint.clone(),
            signer,
            Arc::new(move |_, _| Ok(serving.fork())),
        )
        .await?;
        // v1.10.0 sent neither route nor allow_model_fallback for an implicit
        // selection, but did enable retries for recoverable OpenAI rate limits.
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(120))
            .build()?
            .post(format!(
                "http://{}/v1/sessions/implicit-{status}/turn",
                gateway.addr()
            ))
            .header(GRANT_HEADER, grant.expose())
            .header("x-jcode-client-version", "1.10.0+release.abcdef0.au")
            .header(CAPABILITIES_HEADER, "turns.v1,turns.recovery.v1")
            .header(TURN_ID_HEADER, "first")
            .header(STREAM_TURN_HEADER, "1")
            .header(SERVING_MODEL_HEADER, "1")
            .json(&json!({"provider":"openai", "prompt":"hi", "context": {
                "allow_account_failover": false, "retry_recoverable_rate_limits": true,
                "history": [], "system": null,
                "current_message": {"role":"user", "content":[{"type":"text", "text":"hi"}]}
            }}))
            .send()
            .await?
            .error_for_status()?;
        let stream = response.text().await?;
        provider.fetch_routing().await?;
        server.await?;
        let end: Value = serde_json::from_str(
            stream
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix("data: "))
                .expect("missing turn result"),
        )?;
        assert_eq!(end["type"], "end");
        let body = end["body"].as_str().unwrap();
        if status == 200 {
            assert_eq!(end["status"], "200 OK", "{body}");
            let result: Value = serde_json::from_str(body)?;
            assert_eq!(result["response"], "hello");
            assert_eq!(result["served_account"], "openai:a");
            assert_eq!(result["served_model"], "gpt-6-luna");
        } else {
            assert_eq!(end["status"], "429 Too Many Requests", "{body}");
            assert!(
                body.contains("usage limit") && body.contains("Resets in 1h"),
                "{body}"
            );
            assert!(!body.contains("model_not_in_accessible_catalog"), "{body}");
        }
    }
    Ok(())
}
