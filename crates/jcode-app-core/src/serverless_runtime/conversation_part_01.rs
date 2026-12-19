// Purpose: Preserve the conversation implementation in bounded source parts.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{StreamEvent, ToolDefinition};
    use crate::provider::{EventStream, Provider};
    use jcode_serverless::auth_proxy::{GRANT_HEADER, TenantGrantSigner};
    use jcode_serverless::{SecretString, TenantId};
    use std::sync::{Arc, Mutex};

    /// Each request's messages and system prompt, in arrival order.
    type ObservedRequests = Arc<Mutex<Vec<(Vec<Message>, String)>>>;

    #[derive(Clone, Default)]
    struct ObservingProvider {
        requests: ObservedRequests,
        tool_first: bool,
    }

    #[async_trait::async_trait]
    impl Provider for ObservingProvider {
        async fn complete(
            &self,
            messages: &[Message],
            _tools: &[ToolDefinition],
            system: &str,
            _resume: Option<&str>,
        ) -> Result<EventStream> {
            let step = {
                let mut requests = self.requests.lock().unwrap();
                requests.push((messages.to_vec(), system.to_string()));
                requests.len()
            };
            if self.tool_first && step == 1 {
                return Ok(Box::pin(futures::stream::iter(vec![
                    Ok(StreamEvent::ToolUseStart { id: "gateway-env-1".into(), name: "env".into() }),
                    Ok(StreamEvent::ToolInputDelta(serde_json::json!({"action":"list", "intent":"inspect connected execution environments"}).to_string())),
                    Ok(StreamEvent::ToolUseEnd),
                    Ok(StreamEvent::MessageEnd { stop_reason: Some("tool_use".into()) }),
                ])));
            }
            Ok(Box::pin(futures::stream::iter(vec![
                Ok(StreamEvent::TextDelta("native answer".into())),
                Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                }),
            ])))
        }
        fn name(&self) -> &str {
            "mock-native-conversation"
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(self.clone())
        }
    }

    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }

    #[tokio::test]
    #[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
    async fn gateway_provider_receives_native_history_and_legacy_second_turn_is_tenant_scoped() {
        let _guard = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
        crate::env::set_var("JCODE_HOME", home.path());
        crate::config::Config::invalidate_cache();
        let storage = tempfile::tempdir().unwrap();
        let signer = TenantGrantSigner::new(SecretString::new("native-conversation-test"));
        let tenant_a = TenantId::remote("conversation-a").unwrap();
        let tenant_b = TenantId::remote("conversation-b").unwrap();
        let grant_a = signer.issue(&tenant_a, "anthropic", 60);
        let grant_b = signer.issue(&tenant_b, "anthropic", 60);
        let observed = ObservingProvider {
            tool_first: true,
            ..Default::default()
        };
        let observed_factory = observed.clone();
        let factory: crate::serverless_runtime::ProviderFactory =
            Arc::new(move |_, _| Ok(Arc::new(observed_factory.clone())));
        let gateway = crate::serverless_runtime::start_agent_gateway(
            "127.0.0.1:0".parse().unwrap(),
            storage.path().to_path_buf(),
            "http://127.0.0.1:1".into(),
            signer,
            factory,
        )
        .await
        .unwrap();
        let url = format!("http://{}/v1/sessions/same-session/turn", gateway.addr());
        let original: Vec<Message> = serde_json::from_value(serde_json::json!([
            {"role":"user", "content":[{"type":"text", "text":"first original prompt"}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"read-1", "name":"read", "input":{"file_path":"image.png"}, "thought_signature":"signature"}]},
            {"role":"user", "content":[{"type":"tool_result", "tool_use_id":"read-1", "content":"unmodified tool result"}, {"type":"image", "media_type":"image/png", "data":"history-image"}]},
            {"role":"assistant", "content":[{"type":"text", "text":"first original answer"}]},
            {"role":"user", "content":[{"type":"text", "text":"second native prompt"}, {"type":"image", "media_type":"image/png", "data":"current-image"}]}
        ])).unwrap();
        let (prompt, context) = crate::serverless_client::conversation::prepare_turn(
            &original,
            "tenant A custom system",
        )
        .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(&url)
            .header(GRANT_HEADER, grant_a.expose())
            .json(&TurnRequest {
                plan_title: None,
                prompt,
                provider: "anthropic".into(),
                context: Some(context),
            })
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["response"],
            "native answer"
        );
        {
            let requests = observed.requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            let actual = &requests[0].0;
            assert!(
                actual.windows(original.len()).any(|window| {
                    window.iter().zip(&original).all(|(a, b)| {
                        a.role == b.role
                            && serde_json::to_value(&a.content).unwrap()
                                == serde_json::to_value(&b.content).unwrap()
                    })
                }),
                "provider did not receive the original native message sequence"
            );
            assert_eq!(requests[0].1, "tenant A custom system");
        }
        // The relay only received the final text, never the gateway's env tool
        // round. Its next complete() must extend native gateway history rather
        // than replace it with this text-only local view.
        let mut relay = original.clone();
        relay[0].timestamp = Some(chrono::Utc::now());
        relay.push(text_message(Role::Assistant, "native answer".into()));
        relay.push(text_message(Role::User, "relay follow-up".into()));
        let (prompt, context) =
            crate::serverless_client::conversation::prepare_turn(&relay, "tenant A custom system")
                .unwrap();
        let response = client
            .post(&url)
            .header(GRANT_HEADER, grant_a.expose())
            .json(&TurnRequest {
                plan_title: None,
                prompt,
                provider: "anthropic".into(),
                context: Some(context),
            })
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
        {
            let requests = observed.requests.lock().unwrap();
            assert_eq!(requests.len(), 3);
            let actual = &requests[2].0;
            assert!(
                actual
                    .iter()
                    .flat_map(|message| message.content.iter())
                    .any(|block| matches!(block,
                ContentBlock::ToolUse { id, name, .. } if id == "gateway-env-1" && name == "env"))
            );
            assert!(
                actual
                    .iter()
                    .flat_map(|message| message.content.iter())
                    .any(|block| matches!(block,
                ContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == "gateway-env-1"))
            );
            let value = serde_json::to_value(actual).unwrap().to_string();
            assert!(value.contains("current-image"));
            assert!(value.contains("relay follow-up"));
        }
        // Prompt-only clients must continue the stored native transcript too.
        let response = client
            .post(&url)
            .header(GRANT_HEADER, grant_a.expose())
            .json(&serde_json::json!({"prompt":"legacy follow-up"}))
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
        {
            let requests = observed.requests.lock().unwrap();
            assert_eq!(requests.len(), 4);
            let value = serde_json::to_value(&requests[3].0).unwrap().to_string();
            for expected in [
                "first original prompt",
                "unmodified tool result",
                "history-image",
                "current-image",
                "native answer",
                "legacy follow-up",
                "gateway-env-1",
            ] {
                assert!(value.contains(expected), "lost {expected} on second turn");
            }
            assert_eq!(requests[3].1, "tenant A custom system");
        }
        // Identical public session ids never select another tenant's transcript.
        let response = client
            .post(&url)
            .header(GRANT_HEADER, grant_b.expose())
            .json(&serde_json::json!({"prompt":"tenant B first turn"}))
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
        let requests = observed.requests.lock().unwrap();
        assert_eq!(requests.len(), 5);
        let value = serde_json::to_value(&requests[4].0).unwrap().to_string();
        assert!(value.contains("tenant B first turn"));
        assert!(!value.contains("unmodified tool result"));
        assert!(!value.contains("current-image"));
        assert!(!requests[4].1.contains("tenant A custom system"));
    }

    #[test]
    fn legacy_transcript_fallback_and_explicit_empty_history() {
        let _guard = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
        crate::env::set_var("JCODE_HOME", home.path());
        let root = tempfile::tempdir().unwrap();
        let ctx = TenantContext::remote(
            TenantId::remote("legacy").unwrap(),
            root.path(),
            "http://127.0.0.1:1",
            SecretString::new("grant"),
        )
        .unwrap();
        ctx.store
            .write_scoped(
                "sessions/shared.json",
                br#"{"turns":[{"prompt":"old prompt","response":"old answer"}]}"#,
            )
            .unwrap();
        let mut session = Session::create(None, None);
        let mut req = TurnRequest {
            plan_title: None,
            prompt: "new prompt".into(),
            provider: "anthropic".into(),
            context: None,
        };
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(session.messages.len(), 3);
        req.context = Some(TurnContext {
            worker_owns_loop: false,
            inference_binding: None,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            reasoning_effort: None,
            history: Vec::new(),
            system: None,
            current_message: None,
        });
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(session.messages.len(), 1);
        assert!(session.system_prompt.is_none());
        ctx.store
            .write_scoped("sessions/shared.json", b"corrupt")
            .unwrap();
        req.context = None;
        assert!(restore(&ctx, "shared", &req, &mut session).is_err());

        let baseline = serde_json::json!([
            {"role":"user", "content":[{"type":"text", "text":"old prompt"}]},
            {"role":"assistant", "content":[{"type":"text", "text":"old answer"}]}
        ]);
        let native = serde_json::json!([
            {"role":"user", "content":[{"type":"text", "text":"old prompt"}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"native-only", "name":"env", "input":{"action":"list"}}]},
            {"role":"user", "content":[{"type":"tool_result", "tool_use_id":"native-only", "content":"native-only result"}]},
            {"role":"assistant", "content":[{"type":"text", "text":"old answer"}]}
        ]);
        ctx.store
            .write_scoped(
                "sessions/shared.json",
                &serde_json::to_vec(&serde_json::json!({
                    "turns": [{"prompt":"old prompt", "response":"old answer"}],
                    "context": {"history": native, "system":"saved system"},
                    "relay_history": baseline,
                }))
                .unwrap(),
            )
            .unwrap();
        req.context = Some(TurnContext {
            worker_owns_loop: false,
            inference_binding: None,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            reasoning_effort: None,
            history: baseline.as_array().unwrap().clone(),
            system: Some("current system".into()),
            current_message: None,
        });
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(
            session.messages.len(),
            5,
            "matching relay baseline must retain native tools"
        );
        assert_eq!(session.system_prompt.as_deref(), Some("current system"));

        // New relay-side reminders extend native history, not the lossy view.
        req.context
            .as_mut()
            .unwrap()
            .history
            .push(serde_json::json!({
                "role":"user", "content":[{"type":"text", "text":"new relay reminder"}]
            }));
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(session.messages.len(), 6);

        req.context.as_mut().unwrap().history[0]["content"][0]["text"] = "edited prefix".into();
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(
            session.messages.len(),
            4,
            "edited prefix starts a new history"
        );
        assert!(
            !serde_json::to_string(&session.messages)
                .unwrap()
                .contains("native-only")
        );

        req.context.as_mut().unwrap().history = baseline.as_array().unwrap()[..1].to_vec();
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(
            session.messages.len(),
            2,
            "truncated history must not reuse future native rounds"
        );
        req.context.as_mut().unwrap().history.clear();
        req.context.as_mut().unwrap().system = None;
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(session.messages.len(), 1);
        assert!(session.system_prompt.is_none());
    }
}
