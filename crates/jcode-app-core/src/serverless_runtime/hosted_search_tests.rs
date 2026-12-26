// Purpose: Trace streamed search input and replayed tool results across a provider round.
// Invariants: Execute one search and preserve the final tool items in history.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/hosted_search_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn hosted_search_streams_one_input_before_exec_and_replays_the_final_items() -> Result<()> {
    use crate::message::ContentBlock;
    use serde_json::{Value, json};

    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let search = json!({"type":"web_search_call","id":"ws_search","status":"completed",
        "action":{"type":"search","queries":["rust", "cargo"],"intent":"Check releases",
            "sources":[{"title":"Releases", "url":"https://example.org/releases"}]}});
    let failed = json!({"type":"web_search_call","id":"ws_failed","status":"failed"});
    let mut body = String::new();
    for frame in [
        json!({"type":"response.output_item.added","item":{"type":"web_search_call","id":"ws_search","status":"in_progress"}}),
        json!({"type":"response.output_item.added","item":{"type":"web_search_call","id":"ws_failed","status":"searching"}}),
        json!({"type":"response.output_item.added","item":{"type":"web_search_call","id":"ws_search","status":"searching"}}),
        json!({"type":"response.output_item.done","item":failed}),
        json!({"type":"response.output_item.done","item":search}),
    ] {
        body.push_str(&format!("data: {frame}\n\n"));
    }
    body.push_str(&responses_sse("Found it."));
    let (release, gate) = tokio::sync::oneshot::channel();
    let (provider, server) = native_mock(
        "openai",
        vec![
            ("get /v1/vault/routing ", 200, openai_routing_response()),
            (
                "x-jcode-provider: openai\r\n",
                200,
                credential(PRIMARY_SECRET),
            ),
            (PRIMARY_SECRET, 200, body),
        ],
        Some(gate),
    )
    .await;
    provider.set_model("openai-oauth@a:gpt-6.1-sol")?;
    let mut agent = crate::agent::Agent::new(Arc::new(provider), crate::tool::Registry::empty());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let turn = agent.run_once_streaming_mpsc("Look it up", vec![], None, tx);
    let collect = async move {
        let mut events = Vec::new();
        let mut release = Some(release);
        while let Some(event) = rx.recv().await {
            let event = serde_json::to_value(event).unwrap();
            if event["type"] == "tool_start" && event["id"] == "ws_search" {
                // The provider cannot finish until the client sees this start.
                release.take().unwrap().send(()).unwrap();
            }
            if event["type"].as_str().unwrap().starts_with("tool_") {
                events.push(event);
            }
        }
        events
    };
    let (result, events) = tokio::time::timeout(std::time::Duration::from_secs(120), async {
        tokio::join!(turn, collect)
    })
    .await?;
    result?;
    server.await?;
    let timeline: Vec<_> = events
        .iter()
        .map(|e| (e["type"].as_str().unwrap(), e["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        timeline,
        [
            ("tool_start", "ws_search"),
            ("tool_start", "ws_failed"),
            ("tool_exec", "ws_failed"),
            ("tool_done", "ws_failed"),
            ("tool_input", "ws_search"),
            ("tool_exec", "ws_search"),
            ("tool_done", "ws_search"),
        ]
    );
    assert_eq!(events[0]["name"], "web_search");
    assert_eq!(events[3]["output"], "Web search failed");
    assert!(events[3]["error"].is_string());
    assert!(events[6].get("error").is_none());
    assert!(
        events[6]["output"]
            .as_str()
            .unwrap()
            .contains("https://example.org/releases")
    );
    let input: Value = serde_json::from_str(events[4]["delta"].as_str().unwrap())?;
    assert_eq!(
        input,
        json!({"query":"rust, cargo", "queries":["rust", "cargo"], "intent":"Check releases"})
    );
    let session = agent.session_for_history();
    let items: Vec<_> = session
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|block| match block {
            ContentBlock::ProviderNative { item, .. } => Some(item),
            _ => None,
        })
        .collect();
    assert_eq!(items, [&failed, &search]);
    let saved = agent
        .get_history()
        .into_iter()
        .filter_map(|m| m.tool_data)
        .find(|t| t.id == "ws_search")
        .unwrap();
    assert_eq!(saved.input, input);
    assert_eq!(saved.intent.as_deref(), Some("Check releases"));
    Ok(())
}
