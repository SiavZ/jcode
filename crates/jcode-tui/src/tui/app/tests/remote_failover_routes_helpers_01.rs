// Purpose: Drive an Antigravity individual quota error with and without route API metadata.
// Invariants: Immediate failover schedules the alternate route and resend without a rate-limit hold.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_failover_routes_helpers_01.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]


#[test]
fn test_antigravity_individual_quota_429_immediately_auto_fails_over_without_rate_limit_hold() {
    let antigravity_429 = r#"Antigravity generateContent failed (HTTP 429 Too Many Requests): {
  "error": {
    "code": 429,
    "message": "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h16m14s.",
    "status": "RESOURCE_EXHAUSTED",
    "details": [
      {
        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
        "reason": "QUOTA_EXHAUSTED",
        "metadata": {
          "model": "gemini-4-neon-low",
          "quotaResetDelay": "2h16m14.39368445s"
        }
      },
      {
        "@type": "type.googleapis.com/google.rpc.RetryInfo",
        "retryDelay": "8174.393684450s"
      }
    ]
  }
}"#;

    for initial_route_api_method in [Some("https".to_string()), None] {
        with_temp_jcode_home(|| {
            write_test_config(
                "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = true\n",
            );
            let label = "openai-otter";
            crate::auth::codex::upsert_account_from_tokens(label, "fake-access", "fake-fox-refresh", None, None).unwrap();
            crate::provider::populate_account_models_for_scope(label, vec!["gpt-5.4".into()]);
            crate::provider::clear_openai_provider_unavailability_for_account_label(Some(label));
            crate::auth::account_pool::AccountPool {
                members: vec!["antigravity".into(), "openai:openai-otter".into()],
                excluded: vec![],
                ..Default::default()
            }
            .save()
            .unwrap();

            let rt = tokio::runtime::Runtime::new().unwrap();
            let _guard = rt.enter();
            let mut app = create_test_app();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            app.is_remote = true;
            app.remote_provider_name = Some("Antigravity".into());
            app.remote_provider_model = Some("gemini-4-neon-low".into());
            app.session.route_api_method = initial_route_api_method.clone();
            app.remote_model_options = vec![
                crate::provider::ModelRoute {
                    model: "gemini-4-neon-high".into(),
                    provider: "Antigravity".into(),
                    api_method: "https".into(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                    catalog_metadata: None,
                },
                crate::provider::ModelRoute {
                    model: "gpt-5.4".into(),
                    provider: "OpenAI".into(),
                    api_method: "openai-oauth@openai-otter".into(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                    catalog_metadata: None,
                },
            ];
            app.is_processing = true;
            app.status = ProcessingStatus::Streaming;
            app.current_message_id = Some(42);
            app.rate_limit_pending_message = Some(PendingRemoteMessage {
                jarvis_voice: false,
                content: "keep going".into(),
                images: vec![],
                is_system: false,
                system_reminder: None,
                auto_retry: false,
                retry_attempts: 0,
                retry_at: None,
                overload_attempts: 0,
            });

            app.handle_server_event(
                crate::protocol::ServerEvent::Error {
                    id: 42,
                    message: antigravity_429.to_string(),
                    server_resumes: false,
                    retry_after_secs: None,
                },
                &mut remote,
            );

            assert!(
                app.rate_limit_reset.is_none(),
                "exhausted Antigravity quota must not park on rate_limit_reset (route_api_method={initial_route_api_method:?})"
            );
            assert!(
                app.pending_fallback_offer.is_none(),
                "pooled Antigravity failover must be automatic, not a manual Ctrl+Y offer (route_api_method={initial_route_api_method:?})"
            );
            assert_eq!(
                app.pending_automatic_failover_route
                    .as_ref()
                    .map(|route| (route.api_method.as_str(), route.model.as_str())),
                Some(("openai-oauth@openai-otter", "gpt-5.4")),
                "must immediately stage failover to next pooled account (route_api_method={initial_route_api_method:?})"
            );
            assert_eq!(
                app.pending_fallback_resend
                    .as_ref()
                    .map(|payload| payload.content.as_str()),
                Some("keep going"),
                "must retain failed turn payload for automatic resend"
            );
        });
    }
}
