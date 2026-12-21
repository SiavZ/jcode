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

    #[test]
    fn interleave_live_event_marks_human_input_and_keeps_notice_roles() {
        for role in [
            None,
            Some("system"),
            Some("background_task"),
            Some("file_activity"),
            Some("jarvis_user"),
        ] {
            let live = live_event(crate::protocol::ServerEvent::SoftInterruptInjected {
                content: "same".into(),
                display_role: role.map(str::to_owned),
                point: "D".into(),
                tools_skipped: None,
                client_ids: vec![],
            })
            .unwrap();
            let wire = serde_json::to_value(live).unwrap();
            assert_eq!(wire["display_role"], role.unwrap_or("user"));
        }
    }

    #[tokio::test]
    async fn gateway_asap_wakes_live_wait_after_queueing() {
        let session = "gateway-asap-wait";
        let queue = jcode_agent_runtime::SoftInterruptQueue::default();
        let wake = crate::wait_registry::user_input_arrived(session);
        tokio::pin!(wake);
        enqueue_interleaves(session, &queue, vec![]);
        assert!(futures::poll!(&mut wake).is_pending());
        enqueue_interleaves(
            session,
            &queue,
            serde_json::from_value(serde_json::json!([
                {"content": "change direction", "client_id": "asap-1"},
                {"content": "change direction", "display_role": "jarvis_user"}
            ]))
            .unwrap(),
        );
        assert!(futures::poll!(&mut wake).is_ready());
        let pending = queue.lock().unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(
            pending[0].source,
            jcode_agent_runtime::SoftInterruptSource::User
        );
        assert_eq!(pending[0].client_id.as_deref(), Some("asap-1"));
        assert_eq!(
            pending[1].source,
            jcode_agent_runtime::SoftInterruptSource::JarvisUser
        );
    }

    #[derive(Clone, Default)]
    struct ObservingProvider {
        requests: ObservedRequests,
        tool_first: bool,
        html_first: bool,
        html_offers: Arc<Mutex<Vec<bool>>>,
        reject_first: Option<&'static str>,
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
            if step == 1
                && let Some(error) = self.reject_first
            {
                anyhow::bail!(error);
            }
            self.html_offers
                .lock()
                .unwrap()
                .push(_tools.iter().any(|t| t.name == "inline_html"));
            if self.html_first && step == 1 {
                return Ok(Box::pin(futures::stream::iter(vec![
                    Ok(StreamEvent::ToolUseStart {
                        id: "card-1".into(),
                        name: "inline_html".into(),
                    }),
                    Ok(StreamEvent::ToolInputDelta(
                        serde_json::json!({"title":"XPS", "html":"<p>Two programs</p>"})
                            .to_string(),
                    )),
                    Ok(StreamEvent::ToolUseEnd),
                    Ok(StreamEvent::MessageEnd {
                        stop_reason: Some("tool_use".into()),
                    }),
                ])));
            }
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
        fn supports_compaction(&self) -> bool {
            self.reject_first.is_some()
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
    async fn gateway_inline_html_is_executed_only_for_the_submitting_turn() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let signer = TenantGrantSigner::new(SecretString::new("preview-contract-test"));
        let grant = signer.issue(&TenantId::remote("preview-phone").unwrap(), "anthropic", 60);
        let observed = ObservingProvider {
            html_first: true,
            ..Default::default()
        };
        let provider = observed.clone();
        let gateway = crate::serverless_runtime::start_agent_gateway(
            "127.0.0.1:0".parse().unwrap(),
            storage.path().to_owned(),
            "http://127.0.0.1:1".into(),
            signer,
            Arc::new(move |_, _| Ok(Arc::new(provider.clone()))),
        )
        .await
        .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{}/v1/sessions/preview/turn", gateway.addr());
        let store = jcode_serverless::TenantStore::for_tenant(
            storage.path(),
            TenantId::remote("preview-phone").unwrap(),
        )
        .unwrap();
        let (prompt, mut context) = crate::serverless_client::conversation::prepare_turn(
            &[Message::user("show a diagram")],
            "",
        )
        .unwrap();
        context.supports_inline_html = true;
        for request in [
            serde_json::json!({"provider":"anthropic", "prompt":prompt, "context":context}),
            serde_json::json!({"provider":"anthropic", "prompt":"legacy follow-up"}),
        ] {
            let response = client
                .post(&url)
                .header(GRANT_HEADER, grant.expose())
                .json(&request)
                .send()
                .await
                .unwrap();
            let status = response.status();
            let body = response.text().await.unwrap();
            assert!(status.is_success(), "{status}: {body}");
            // The model sees a timing-decorated copy. UI clients replay the
            // exact tool receipts in the durable native transcript instead.
            let bytes = store.read_scoped("sessions/preview.json").unwrap();
            let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(saved["context"].get("supports_inline_html").is_none());
            let messages: Vec<Message> =
                serde_json::from_value(saved["context"]["history"].clone()).unwrap();
            assert!(messages.iter().flat_map(|m| &m.content).any(|b| matches!(b,
                ContentBlock::ToolUse { id, name, input, .. } if id == "card-1" && name == "inline_html" && input["html"] == "<p>Two programs</p>")));
            assert!(messages.iter().flat_map(|m| &m.content).any(|b| matches!(b,
                ContentBlock::ToolResult { tool_use_id, content, .. } if tool_use_id == "card-1" && content == jcode_harness_api::inline_html::RECEIPT)));
        }
        assert_eq!(*observed.html_offers.lock().unwrap(), [true, true, false]);
    }

    #[tokio::test]
    async fn gateway_retries_context_overflow_and_saves_reduced_history() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        for error in [
            "Stream error: invalid_request_error (context_length_exceeded): Your input exceeds the context window of this model.",
            "Anthropic API error (400 Bad Request): prompt is too long: 1478156 tokens > 1000000 maximum",
        ] {
            let observed = Arc::new(ObservingProvider {
                reject_first: Some(error),
                ..Default::default()
            });
            let mut session = Session::create(None, None);
            session.use_external_store();
            for i in 0..41 {
                let role = if i % 2 == 0 {
                    Role::User
                } else {
                    Role::Assistant
                };
                session.add_message(
                    role.clone(),
                    text_message(role, format!("turn {i}")).content,
                );
            }
            let registry = crate::serverless_runtime::serverless_registry(observed.clone()).await;
            let mut agent = Agent::new_with_session(observed.clone(), registry, session, None);
            let result = execute(&mut agent, None).await.unwrap();
            assert_eq!(result.response, "native answer");
            let requests = observed.requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert!(requests[1].0.len() < requests[0].0.len());
            let saved = result.context.unwrap().history;
            assert!(saved.len() < requests[0].0.len());
            assert!(saved.iter().any(|m| m.to_string().contains("turn 40")));
            assert!(saved.last().unwrap().to_string().contains("native answer"));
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
        let ctx = TenantContext::hosted(
            TenantId::remote("legacy").unwrap(),
            root.path(),
            "http://127.0.0.1:1",
            &jcode_serverless::auth_proxy::TenantGrantSigner::new(SecretString::new("grant")),
            "test",
            60,
        )
        .unwrap();
        ctx.store()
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
            jarvis: None,
            worker_owns_loop: false,
            worker_handles_tools: false,
            inference_binding: None,
            feedback_enabled: false,
            supports_inline_html: false,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            allow_model_fallback: None,
            retry_recoverable_rate_limits: false,
            reasoning_effort: None,
            history: Vec::new(),
            system: None,
            current_message: None,
        });
        restore(&ctx, "shared", &req, &mut session).unwrap();
        assert_eq!(session.messages.len(), 1);
        assert!(session.system_prompt.is_none());
        ctx.store()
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
        ctx.store()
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
            jarvis: None,
            worker_owns_loop: false,
            worker_handles_tools: false,
            inference_binding: None,
            feedback_enabled: false,
            supports_inline_html: false,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            allow_model_fallback: None,
            retry_recoverable_rate_limits: false,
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
