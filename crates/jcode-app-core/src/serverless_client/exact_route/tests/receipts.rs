// Purpose: Check serving account and model updates through handoff, retry and rebinding.
// Invariants: Discard stale receipts and invalidate old streams on a selection or session change.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/exact_route/tests/receipts.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;

use super::super::super::live_relay::RelayItem::Event;

#[test]
fn serverless_served_credential_supersedes_pin_until_route_switch() {
    use jcode_provider_core::ResolvedCredential;
    let provider = gateway();
    provider.set_model("claude-oauth@work:opus").unwrap();
    provider.lock_serving().account = Some("anthropic-api".into());
    assert_eq!(
        provider.active_resolved_credential(),
        Some(ResolvedCredential::ApiKey)
    );
    assert_eq!(provider.serving_oauth_account_label(), None);
    provider.set_model("claude-oauth@other:opus").unwrap();
    assert_eq!(provider.serving_account_key(), None);
    assert_eq!(
        provider.serving_oauth_account_label().as_deref(),
        Some("other")
    );
}

#[tokio::test]
async fn serverless_model_is_a_validated_receipt_not_a_selected_route() {
    use super::super::super::live_relay::serving_stream;
    use crate::message::StreamEvent;
    use futures::StreamExt;

    let provider = gateway();
    let selected = provider.model();
    assert_eq!(selected, "anthropic (runtime.jcode.sh)");
    assert_eq!(provider.serving_provider().as_deref(), Some("anthropic"));
    assert_eq!(provider.serving_model(), None);
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let mut stream = serving_stream(&provider, "anthropic", rx);
    for model in [
        selected.as_str(),
        "",
        "  ",
        "unknown",
        "serverless",
        "invalid\nmodel",
        "https://private",
        "sk-example",
        "gpt-wrong-family",
        "claude-actual",
        "claude-actual",
        "claude-late",
    ] {
        tx.try_send(Event(Ok(StreamEvent::ResolvedModel {
            model: model.into(),
        })))
        .unwrap();
    }
    drop(tx);
    assert_eq!(
        provider.serving_model(),
        None,
        "queued events must not overtake consumption"
    );
    assert!(matches!(stream.next().await.unwrap().unwrap(),
        StreamEvent::ResolvedModel { model } if model == "claude-actual"));
    assert_eq!(provider.serving_model().as_deref(), Some("claude-actual"));
    assert_eq!(provider.model(), selected);
    assert!(provider.lock_selection().route.is_none());
    assert_eq!(provider.fork().serving_model(), None);

    provider.set_model("openai").unwrap();
    assert_eq!(provider.serving_model(), None);
    assert_eq!(provider.serving_provider().as_deref(), Some("openai"));
    provider.set_model("anthropic").unwrap();
    assert!(
        stream.next().await.is_none(),
        "old stream survived a route round trip"
    );
    assert_eq!(provider.serving_model(), None);
}

#[tokio::test]
async fn legacy_call_clears_model_and_supersedes_queued_receipts_on_the_same_route() {
    use super::super::super::live_relay::serving_stream;
    use crate::message::StreamEvent;
    use futures::StreamExt;

    let provider = gateway();
    provider.set_model("openai-oauth@work:gpt-alias").unwrap();
    provider.lock_serving().account = Some("openai-api".into());
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let mut old = serving_stream(&provider, "openai", rx);
    for model in ["gpt-live", "gpt-live", "gpt-refined", "gpt-late"] {
        tx.try_send(Event(Ok(StreamEvent::ResolvedModel {
            model: model.into(),
        })))
        .unwrap();
    }
    drop(tx);
    for expected in ["gpt-live", "gpt-refined"] {
        assert!(matches!(old.next().await.unwrap().unwrap(),
            StreamEvent::ResolvedModel { model } if model == expected));
        assert_eq!(provider.serving_model().as_deref(), Some(expected));
        assert_eq!(provider.serving_account_key(), None);
    }
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let mut legacy = serving_stream(&provider, "openai", rx);
    assert_eq!(provider.serving_model(), None);
    tx.try_send(Event(Ok(StreamEvent::MessageEnd { stop_reason: None })))
        .unwrap();
    assert!(matches!(
        legacy.next().await,
        Some(Ok(StreamEvent::MessageEnd { .. }))
    ));
    assert!(old.next().await.is_none());
    assert_eq!(provider.serving_model(), None);
    assert_eq!(provider.model(), "gpt-alias");
    assert_eq!(
        provider.active_route_api_method().as_deref(),
        Some("openai-oauth@work")
    );
}

#[tokio::test]
async fn hosted_receipt_reconfirms_same_identity_after_handoff_or_rollback() -> Result<()> {
    use super::super::super::{
        handoff::FinishedTurn,
        live_relay::{self, RelayItem},
    };
    use crate::message::StreamEvent as S;
    use futures::StreamExt;
    use jcode_provider_core::ResolvedCredential::ApiKey;
    let provider = gateway();
    provider.set_model("openai-api:gpt-5.4")?;
    for reset in [
        RelayItem::Reset,
        Event(Ok(S::RetryRollback { attempt: 1, max: 2 })),
    ] {
        let (tx, rx) = tokio::sync::mpsc::channel(12);
        let mut stream = live_relay::serving_stream(&provider, "openai", rx);
        let rollback = matches!(reset, Event(_));
        let account = Some("openai-api".to_owned());
        let model = Some("gpt-5.4".to_owned());
        for e in live_relay::identity_events(account.clone(), model.clone()) {
            tx.try_send(Event(Ok(e))).unwrap();
        }
        tx.try_send(reset).unwrap();
        live_relay::finish(
            &tx,
            FinishedTurn {
                response: String::new(),
                served_account: account,
                served_model: model,
                response_usage: None,
            },
            "openai",
            &Default::default(),
            None,
        )
        .await;
        drop(tx);
        for round in 0..2 {
            if rollback && round == 1 {
                assert!(matches!(
                    stream.next().await.unwrap()?,
                    S::RetryRollback { .. }
                ));
                assert_eq!(provider.active_resolved_credential(), None);
                assert_eq!(provider.serving_model(), None);
            }
            assert!(
                matches!(stream.next().await.unwrap()?, S::ServingAccount {account_key} if account_key == "openai-api")
            );
            assert_eq!(provider.active_resolved_credential(), Some(ApiKey));
            assert!(
                matches!(stream.next().await.unwrap()?, S::ResolvedModel {model} if model == "gpt-5.4")
            );
        }
        assert!(matches!(
            stream.next().await.unwrap()?,
            S::MessageEnd { .. }
        ));
        assert!(stream.next().await.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn hosted_receipt_without_account_clears_pin_and_same_model_progress() -> Result<()> {
    use super::super::super::{handoff::FinishedTurn, live_relay};
    use crate::message::StreamEvent as S;
    use futures::StreamExt;
    let provider = gateway();
    provider.set_model("openai-oauth@work:gpt-5.4")?;
    for progress in [false, true] {
        provider.lock_serving().account = Some("openai-api".into());
        let (tx, rx) = tokio::sync::mpsc::channel(12);
        let mut stream = live_relay::serving_stream(&provider, "openai", rx);
        let model = Some("gpt-5.4".to_owned());
        if progress {
            for e in live_relay::identity_events(Some("openai-api".into()), model.clone()) {
                tx.try_send(Event(Ok(e))).unwrap();
            }
            assert!(matches!(
                stream.next().await.unwrap()?,
                S::ServingAccount { .. }
            ));
            assert!(matches!(
                stream.next().await.unwrap()?,
                S::ResolvedModel { .. }
            ));
            assert!(provider.active_resolved_credential().is_some());
        }
        live_relay::finish(
            &tx,
            FinishedTurn {
                response: String::new(),
                served_account: None,
                served_model: model,
                response_usage: Some(jcode_serverless::gateway::ResponseUsage {
                    input_tokens: Some(1000),
                    output_tokens: Some(1000),
                    ..Default::default()
                }),
            },
            "openai",
            &Default::default(),
            None,
        )
        .await;
        drop(tx);
        assert!(
            matches!(stream.next().await.unwrap()?, S::ResolvedModel { model } if model == "gpt-5.4")
        );
        assert_eq!(provider.serving_account_key(), None);
        assert_eq!(provider.serving_oauth_account_label(), None);
        assert_eq!(provider.active_resolved_credential(), None);
        assert_eq!(provider.oauth_account_label().as_deref(), Some("work"));
        assert!(matches!(
            stream.next().await.unwrap()?,
            S::InputIncludesCache(true)
        ));
        assert!(matches!(
            stream.next().await.unwrap()?,
            S::TokenUsage {
                input_tokens: Some(1000),
                output_tokens: Some(1000),
                ..
            }
        ));
        assert!(matches!(
            stream.next().await.unwrap()?,
            S::MessageEnd { .. }
        ));
        assert!(stream.next().await.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn serverless_receipt_is_reset_when_the_provider_is_rebound_to_a_new_session() {
    use crate::message::StreamEvent;
    use futures::StreamExt;
    let provider = gateway();
    provider.set_session_id("first");
    provider
        .set_model("openai-oauth@configured:gpt-future")
        .unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(3);
    let mut old = super::super::super::live_relay::serving_stream(&provider, "openai", rx);
    provider.lock_serving().account = Some("openai:rotated".into());
    provider.lock_serving().model = Some("gpt-snapshot".into());
    provider.set_session_id("first");
    assert_eq!(provider.serving_model().as_deref(), Some("gpt-snapshot"));
    assert_eq!(
        provider.serving_oauth_account_label().as_deref(),
        Some("rotated")
    );
    provider.set_session_id("next");
    assert!(provider.serving_account_key().is_none());
    assert_eq!(provider.serving_model(), None);
    assert_eq!(
        provider.serving_oauth_account_label().as_deref(),
        Some("configured")
    );
    provider.lock_serving().account = Some("openai-api".into());
    tx.send(Event(Ok(StreamEvent::ServingAccount {
        account_key: "openai:old".into(),
    })))
    .await
    .unwrap();
    tx.send(Event(Ok(StreamEvent::ResolvedModel {
        model: "gpt-old".into(),
    })))
    .await
    .unwrap();
    tx.send(Event(Ok(StreamEvent::MessageEnd { stop_reason: None })))
        .await
        .unwrap();
    drop(tx);
    assert!(matches!(
        old.next().await,
        Some(Ok(StreamEvent::MessageEnd { .. }))
    ));
    assert_eq!(
        provider.serving_account_key().as_deref(),
        Some("openai-api")
    );
    assert_eq!(provider.serving_model(), None);
}
