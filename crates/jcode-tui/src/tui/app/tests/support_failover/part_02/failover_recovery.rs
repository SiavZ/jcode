// Purpose: Cancel switches, restore request payloads and revalidate the account pool when a countdown expires.
// Invariants: Preserve drafts and images without duplication and restrict cooldowns and automatic retries to eligible accounts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// └── external: std [test]
use super::*;

#[test]
fn test_cancel_pending_provider_failover_clears_countdown() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let (mut app, _active_provider) = create_switchable_test_app("claude");
        let prompt = crate::provider::ProviderFailoverPrompt {
            from_provider: "claude".to_string(),
            from_label: "Anthropic".to_string(),
            to_provider: "openai".to_string(),
            to_label: "OpenAI".to_string(),
            target_route: Some("openai-oauth@openai-fox:gpt-5.4".to_string()),
            reason: "OAuth usage exhausted".to_string(),
            estimated_input_chars: 16_000,
            estimated_input_tokens: 4_000,
        };

        app.handle_turn_error(failover_error_message(&prompt));
        assert!(app.pending_provider_failover.is_some());

        app.pending_turn = true;
        app.cancel_pending_provider_failover("Provider auto-switch canceled");

        assert!(app.pending_provider_failover.is_none());
        assert!(!app.pending_turn);
        let last = app.display_messages.last().expect("display message");
        assert_eq!(last.role, "system");
        assert!(last.content.contains("Auto-switch canceled"));
        assert!(!last.content.contains("cross_provider_failover"));
    });
}

#[test]
fn test_local_failover_revalidates_pool_after_countdown() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let (mut app, active_provider) = create_switchable_test_app("claude");
        let prompt = crate::provider::ProviderFailoverPrompt {
            from_provider: "claude".into(),
            from_label: "Anthropic".into(),
            to_provider: "openai".into(),
            to_label: "OpenAI secondary".into(),
            target_route: Some("openai-oauth@openai-fox:gpt-5.4".into()),
            reason: "OAuth usage exhausted".into(),
            estimated_input_chars: 400,
            estimated_input_tokens: 100,
        };
        app.handle_turn_error(failover_error_message(&prompt));
        assert!(app.pending_provider_failover.is_some());
        let mut pool = crate::auth::account_pool::AccountPool::load();
        pool.excluded.push("openai:openai-fox".into());
        pool.save().unwrap();
        app.pending_provider_failover.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        app.pending_turn = true;
        app.maybe_progress_provider_failover_countdown();
        assert_eq!(active_provider.lock().unwrap().as_str(), "claude");
        assert!(!app.pending_turn);
        assert!(app.pending_provider_failover.is_none());
    });
}

pub(super) fn failover_test_payload(raw_input: Option<&str>) -> FallbackResendPayload {
    FallbackResendPayload {
        retry_attempts: 0,
        content: "expanded failed request".into(),
        raw_input: raw_input.map(str::to_string),
        images: Vec::new(),
        is_system: false,
        auto_retry: false,
        system_reminder: None,
    }
}

#[test]
fn test_restore_failover_payload_keeps_existing_draft_and_raw_request() {
    let mut app = create_test_app();
    app.input = "next request".into();
    app.cursor_pos = 3;
    app.restore_failover_payload(failover_test_payload(Some("original @file request")));
    assert_eq!(app.input, "next request");
    assert_eq!(app.cursor_pos, 3);
    let recovery = &app.display_messages.last().unwrap().content;
    assert!(recovery.contains("Your draft text is preserved"));
    assert!(recovery.contains("original @file request"));
}

#[test]
fn test_restore_failover_payload_does_not_duplicate_matching_input() {
    let mut app = create_test_app();
    app.input = "original request".into();
    app.restore_failover_payload(failover_test_payload(Some("original request")));
    assert_eq!(app.input, "original request");
}

#[test]
fn test_cancel_dispatched_failover_restores_payload_and_clears_inflight_state() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.pending_automatic_failover_request_id = Some(42);
    app.pending_automatic_failover_started = Some(Instant::now());
    app.remote_model_switch_in_flight = true;
    app.pending_fallback_resend = Some(failover_test_payload(Some("held request")));
    app.cancel_pending_provider_failover("Provider auto-switch canceled");
    assert!(app.pending_automatic_failover_request_id.is_none());
    assert!(app.pending_automatic_failover_started.is_none());
    assert!(!app.remote_model_switch_in_flight);
    assert!(app.pending_fallback_resend.is_none());
    assert_eq!(app.input, "held request");
}

#[test]
fn test_restore_failover_payload_preserves_images_without_duplicates() {
    let mut app = create_test_app();
    let existing = ("image/png".into(), "existing-image".into());
    let failed = ("image/jpeg".into(), "failed-image".into());
    app.pending_images.push(existing.clone());
    let mut payload = failover_test_payload(None);
    payload.images = vec![existing.clone(), failed.clone(), failed.clone()];
    app.restore_failover_payload(payload);
    assert_eq!(app.input, "expanded failed request [image 1] [image 2]");
    assert_eq!(app.pending_images, vec![existing, failed]);
}

#[test]
fn test_local_failed_fallback_switch_disarms_pending_turn() {
    let mut app = create_failing_model_switch_test_app();
    assert!(app.offer_fallback_after_error("credentials expired"));
    app.pending_turn = true;
    assert!(app.apply_pending_fallback_offer());
    assert!(!app.pending_turn);
    assert!(app.pending_fallback_offer.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("credentials expired")
    );
}

#[test]
fn test_manual_failover_restores_remote_payload() {
    with_temp_jcode_home(|| {
        for mode in ["manual", "countdown"] {
            assert_manual_failover_restores_remote_payload(mode);
        }
    });
}

fn assert_manual_failover_restores_remote_payload(mode: &str) {
    write_test_config(&format!(
        "[provider]\ncross_provider_failover = \"{mode}\"\n"
    ));
    let mut app = create_test_app();
    app.is_remote = true;
    let prompt = crate::provider::ProviderFailoverPrompt {
        from_provider: "claude".into(),
        from_label: "Anthropic".into(),
        to_provider: "openai".into(),
        to_label: "OpenAI".into(),
        target_route: None,
        reason: "OAuth usage exhausted".into(),
        estimated_input_chars: 0,
        estimated_input_tokens: 0,
    };
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "expanded failed request".into(),
        images: Vec::new(),
        is_system: false,
        auto_retry: false,
        system_reminder: None,
        retry_at: None,
        retry_attempts: 0,
        overload_attempts: 0,
    });
    app.last_submitted_input = Some("original request".into());
    app.handle_turn_error(failover_error_message(&prompt));
    assert_eq!(app.input, "original request");
    assert!(app.pending_provider_failover.is_none());
}

#[test]
fn test_provider_failure_extracts_json_message_and_retains_full_diagnostics() {
    let mut app = create_test_app();
    let error = r#"Anthropic API error (400): {"type":"error","error":{"type":"invalid_request_error","message":"Invalid encrypted_content in search_result"},"request_id":"request-123"}"#;
    app.handle_turn_error(error);
    assert_eq!(app.last_stream_error.as_deref(), Some(error));
    let visible = &app
        .display_messages
        .iter()
        .rev()
        .find(|message| message.role == "error")
        .expect("provider error display message")
        .content;
    assert!(
        visible.contains("Anthropic API error (400): Invalid encrypted_content in search_result")
    );
    assert!(!visible.contains("request_id"));
    assert!(!visible.contains("invalid_request_error"));
}

#[test]
fn test_local_quota_failure_records_only_exhausted_account_cooldown() {
    with_temp_jcode_home(|| {
        seed_failover_openai_accounts();
        crate::provider::clear_openai_provider_unavailability_for_account_label(Some(
            "openai-otter",
        ));
        let mut app = create_test_app();
        app.session.route_api_method = Some("openai-oauth@openai-otter".into());
        app.offer_fallback_after_error("429 usage limit reached; quota exhausted");
        let exhausted = crate::provider::models::provider_unavailability_detail_for_account_label(
            "openai",
            Some("openai-otter"),
        );
        let sibling = crate::provider::models::provider_unavailability_detail_for_account_label(
            "openai",
            Some("openai-fox"),
        );
        crate::provider::clear_openai_provider_unavailability_for_account_label(Some(
            "openai-otter",
        ));
        assert!(exhausted.is_some());
        assert!(sibling.is_none());
    });
}

#[test]
fn test_failover_without_exact_target_is_manual_even_in_countdown_mode() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = true\n",
        );
        let mut app = create_test_app();
        app.handle_turn_error(failover_error_message(
            &crate::provider::ProviderFailoverPrompt {
                from_provider: "claude".into(),
                from_label: "Anthropic".into(),
                to_provider: "openai".into(),
                to_label: "OpenAI".into(),
                target_route: None,
                reason: "OAuth usage exhausted".into(),
                estimated_input_chars: 4_000,
                estimated_input_tokens: 1_000,
            },
        ));
        assert!(app.pending_provider_failover.is_none());
        assert!(!app.pending_turn);
        assert!(
            app.display_messages
                .last()
                .unwrap()
                .content
                .contains("/model")
        );
    });
}

#[test]
fn test_local_failover_revalidates_runtime_source_pool_at_expiry() {
    for (initial_provider, source_key, exclude) in [
        ("claude", "anthropic-api", false),
        ("openai", "openai:openai-otter", true),
    ] {
        with_temp_jcode_home(|| {
            write_test_config(
                "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
            );
            let (mut app, active_provider) = create_switchable_test_app(initial_provider);
            // Deliberately stale metadata must not override runtime identity.
            app.session.route_api_method = Some("claude-oauth@stale-account".into());
            let prompt = crate::provider::ProviderFailoverPrompt {
                from_provider: "stale-provider".into(),
                from_label: "Previous account".into(),
                to_provider: "openai".into(),
                to_label: "OpenAI secondary".into(),
                target_route: Some("openai-oauth@openai-fox:gpt-5.4".into()),
                reason: "OAuth usage exhausted".into(),
                estimated_input_chars: 400,
                estimated_input_tokens: 100,
            };
            app.handle_turn_error(failover_error_message(&prompt));
            assert!(app.pending_provider_failover.is_some());
            let mut pool = crate::auth::account_pool::AccountPool::load();
            pool.members.retain(|member| member != source_key);
            if exclude {
                pool.excluded.push(source_key.into());
            }
            pool.save().unwrap();
            app.pending_provider_failover.as_mut().unwrap().deadline =
                Instant::now() - Duration::from_secs(1);
            app.maybe_progress_provider_failover_countdown();
            assert_eq!(active_provider.lock().unwrap().as_str(), initial_provider);
            assert!(!app.pending_turn);
            assert!(app.pending_provider_failover.is_none());
            assert!(app.display_messages.iter().any(|message| {
                message
                    .content
                    .contains("Source is no longer in the auto-switch pool")
            }));
        });
    }
}
