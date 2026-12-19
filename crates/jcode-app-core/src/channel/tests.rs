// Purpose: Verify Discord message and Jade relay event parsing, relay URL building and registry wiring, with an ignored live relay round trip.
// Invariants: The Jade relay channel registers only when enabled with api base, token and session id, and the live round trip runs only on request.
// Outbound module/file tree:
// crates/jcode-app-core/src/channel/tests.rs
// ├── crates/jcode-app-core/src/channel.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_discord_message_parse() {
    let json = r#"{
        "id": "123456",
        "content": "hello agent",
        "author": {"id": "789", "bot": false}
    }"#;
    let msg: DiscordMessage = serde_json::from_str(json).unwrap();
    assert_eq!(msg.id, "123456");
    assert_eq!(msg.content, "hello agent");
    assert!(!msg.author.bot.unwrap());
}

#[test]
fn test_discord_bot_message_parse() {
    let json = r#"{
        "id": "999",
        "content": "bot response",
        "author": {"id": "111", "bot": true}
    }"#;
    let msg: DiscordMessage = serde_json::from_str(json).unwrap();
    assert!(msg.author.bot.unwrap());
}

#[test]
fn test_relay_events_parse() {
    let json = r#"{
        "events": [
            {"seq": 5, "type": "prompt", "text": "run the tests"},
            {"seq": 6, "type": "prompt", "text": "now lint"}
        ],
        "next_after": 6
    }"#;
    let parsed: RelayEventsResponse = serde_json::from_str(json).unwrap();
    assert_eq!(parsed.events.len(), 2);
    assert_eq!(parsed.events[0].seq, 5);
    assert_eq!(parsed.events[0].text.as_deref(), Some("run the tests"));
    assert_eq!(parsed.next_after, 6);
}

#[test]
fn test_relay_events_empty() {
    let json = r#"{"events": [], "next_after": 0}"#;
    let parsed: RelayEventsResponse = serde_json::from_str(json).unwrap();
    assert!(parsed.events.is_empty());
    assert_eq!(parsed.next_after, 0);
}

#[test]
fn test_relay_url_encoding() {
    assert_eq!(urlencoding_encode("sess-relay-test"), "sess-relay-test");
    assert_eq!(urlencoding_encode("a/b c"), "a%2Fb%20c");
    assert_eq!(urlencoding_encode("user.name~1_2"), "user.name~1_2");
}

#[test]
fn test_relay_url_join() {
    let ch = JadeRelayChannel::new(
        "https://example.com/api".to_string(),
        "tok".to_string(),
        Some("jeremy".to_string()),
        "jeremy".to_string(),
        "sess-1".to_string(),
        true,
    );
    assert_eq!(ch.url("v1/devices"), "https://example.com/api/v1/devices");
    assert_eq!(ch.url("/v1/devices"), "https://example.com/api/v1/devices");
}

#[test]
fn test_relay_registry_wiring() {
    // Disabled: not registered.
    let cfg = SafetyConfig::default();
    let reg = ChannelRegistry::from_config(&cfg);
    assert!(!reg.channel_names().iter().any(|n| n == "jade_relay"));

    // Enabled but incomplete: skipped with a warning.
    let mut cfg = SafetyConfig {
        jade_relay_enabled: true,
        ..SafetyConfig::default()
    };
    let reg = ChannelRegistry::from_config(&cfg);
    assert!(!reg.channel_names().iter().any(|n| n == "jade_relay"));

    // Enabled and complete: registered.
    cfg.jade_relay_api_base = Some("https://example.com/".to_string());
    cfg.jade_relay_token = Some("tok".to_string());
    cfg.jade_relay_session_id = Some("sess-1".to_string());
    let reg = ChannelRegistry::from_config(&cfg);
    assert!(reg.channel_names().iter().any(|n| n == "jade_relay"));
}

/// Live end-to-end test against the real Jade relay. Ignored by default;
/// run with the relay env vars set:
///   JADE_RELAY_API_BASE, JADE_RELAY_TOKEN, JADE_RELAY_TOKEN_ID,
///   JADE_RELAY_USER_ID, JADE_RELAY_SESSION_ID
///   cargo test -p jcode-app-core relay_live -- --ignored --nocapture
#[tokio::test]
#[ignore = "requires live Jade relay credentials"]
async fn test_relay_live_roundtrip() {
    let api_base = match jcode_env::var("JADE_RELAY_API_BASE") {
        Ok(v) => v,
        Err(_) => {
            eprintln!("skipping: JADE_RELAY_API_BASE not set");
            return;
        }
    };
    let token = jcode_env::var("JADE_RELAY_TOKEN").expect("JADE_RELAY_TOKEN");
    let token_id = jcode_env::var("JADE_RELAY_TOKEN_ID").ok();
    let user_id = jcode_env::var("JADE_RELAY_USER_ID").unwrap_or_else(|_| "jeremy".to_string());
    let session_id = jcode_env::var("JADE_RELAY_SESSION_ID")
        .unwrap_or_else(|_| format!("rust-live-{}", chrono::Utc::now().timestamp()));

    let ch = JadeRelayChannel::new(
        api_base,
        token,
        token_id.clone(),
        user_id.clone(),
        session_id.clone(),
        true,
    );

    // 1) heartbeat (device register)
    ch.heartbeat("jcode-test-device").await;

    // 2) baseline cursor: no prompts yet
    let (events, after) = ch.poll_prompts(0, 0).await.expect("baseline poll");
    eprintln!("baseline: {} events, next_after={}", events.len(), after);

    // 3) simulate a cloud client posting a prompt by POSTing a prompt event
    let prompt_text = format!(
        "hello from rust live test {}",
        chrono::Utc::now().timestamp()
    );
    let prompt_body = serde_json::json!({
        "user_id": user_id,
        "type": "prompt",
        "text": prompt_text,
        "origin": "rust-test-client",
    });
    let resp = ch
        .auth(
            ch.client
                .post(ch.url(&format!(
                    "v1/sessions/{}/events",
                    urlencoding_encode(&session_id)
                )))
                .json(&prompt_body),
        )
        .send()
        .await
        .expect("post prompt");
    assert!(
        resp.status().is_success(),
        "post prompt status {}",
        resp.status()
    );

    // 4) the channel polls and sees the prompt
    let (events, after2) = ch.poll_prompts(after, 5).await.expect("poll after prompt");
    assert!(!events.is_empty(), "expected at least one prompt event");
    let prompt_ev = events
        .iter()
        .find(|e| e.text.as_deref() == Some(prompt_text.as_str()))
        .expect("our prompt event present");
    eprintln!("received prompt seq={} after2={}", prompt_ev.seq, after2);

    // 5) the channel posts a response tied to that prompt's seq
    let reply = format!("rust live reply to seq {}", prompt_ev.seq);
    ch.post_response(&reply, prompt_ev.seq)
        .await
        .expect("post response");

    // 6) verify the response is visible (poll all event types via raw GET)
    let verify_url = ch.url(&format!(
        "v1/sessions/{}/events?user_id={}&after=0&types=response&wait=5",
        urlencoding_encode(&session_id),
        urlencoding_encode(&user_id)
    ));
    let verify: RelayEventsResponse = ch
        .auth(ch.client.get(&verify_url))
        .send()
        .await
        .expect("verify get")
        .json()
        .await
        .expect("verify json");
    assert!(
        verify
            .events
            .iter()
            .any(|e| e.text.as_deref() == Some(reply.as_str())),
        "response event should be readable back from the relay"
    );
    eprintln!("LIVE ROUNDTRIP OK: prompt -> poll -> response verified");
}
