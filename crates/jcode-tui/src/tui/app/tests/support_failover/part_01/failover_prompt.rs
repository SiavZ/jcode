// Purpose: Exercise manual and timed switches, first failures and configured auto-poke defaults.
// Invariants: Require appropriate confirmation before retrying and honor the session override of the configured default.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/failover_prompt.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// └── external: std [test]
use super::*;

#[test]
fn test_handle_turn_error_failover_prompt_manual_mode_shows_system_notice() {
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"manual\"\n");
        let mut app = create_test_app();
        let prompt = crate::provider::ProviderFailoverPrompt {
            from_provider: "claude".to_string(),
            from_label: "Anthropic".to_string(),
            to_provider: "openai".to_string(),
            to_label: "OpenAI".to_string(),
            target_route: Some("openai-oauth@openai-fox:gpt-5.4".to_string()),
            reason: "OAuth usage exhausted".to_string(),
            estimated_input_chars: 48_000,
            estimated_input_tokens: 12_000,
        };

        app.handle_turn_error(failover_error_message(&prompt));

        let last = app.display_messages.last().expect("display message");
        assert_eq!(last.role, "system");
        assert!(
            last.content
                .contains("Anthropic unavailable: OAuth usage exhausted")
        );
        assert!(last.content.contains("/model"));
        assert!(!last.content.contains("cross_provider_failover"));
        assert!(last.content.lines().count() <= 2);
        assert!(app.pending_provider_failover.is_none());
    });
}

#[test]
fn test_handle_turn_error_failover_prompt_countdown_can_switch_and_retry() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        let (mut app, active_provider) = create_switchable_test_app("claude");
        let prompt = crate::provider::ProviderFailoverPrompt {
            from_provider: "claude".to_string(),
            from_label: "Anthropic".to_string(),
            to_provider: "openai".to_string(),
            to_label: "OpenAI".to_string(),
            target_route: Some("openai-oauth@openai-fox:gpt-5.4".to_string()),
            reason: "OAuth usage exhausted".to_string(),
            estimated_input_chars: 32_000,
            estimated_input_tokens: 8_000,
        };

        let before = app.display_messages.len();
        app.handle_turn_error(failover_error_message(&prompt));
        let added = &app.display_messages[before..];
        assert_eq!(added.len(), 2, "{added:?}");
        assert_eq!(added[0].role, "error");
        assert!(added[0].content.contains("OAuth usage exhausted"));
        assert_eq!(added[1].role, "system");
        assert!(added[1].content.starts_with("↪ Switching to OpenAI"));
        assert!(!added[1].content.contains('\n'));
        assert!(app.pending_provider_failover.is_some());
        assert_eq!(active_provider.lock().unwrap().as_str(), "claude");
        assert!(!app.pending_turn);
        let pending = app.pending_provider_failover.as_ref().unwrap();
        let remaining = pending.deadline.saturating_duration_since(Instant::now());
        assert!(remaining <= Duration::from_secs(3));
        assert!(remaining > Duration::from_secs(2));
        app.maybe_progress_provider_failover_countdown();
        assert_eq!(active_provider.lock().unwrap().as_str(), "claude");
        assert!(!app.pending_turn);
        assert!(
            app.display_messages
                .last()
                .unwrap()
                .content
                .contains("Esc to cancel")
        );

        if let Some(pending) = app.pending_provider_failover.as_mut() {
            pending.deadline = Instant::now() - Duration::from_secs(1);
        }
        app.maybe_progress_provider_failover_countdown();

        assert!(app.pending_provider_failover.is_none());
        assert!(app.pending_turn);
        assert_eq!(active_provider.lock().unwrap().as_str(), "openai");
        assert_eq!(app.session.model.as_deref(), Some("gpt-5.4"));
        // Cause, switch and retry collapse into one line.
        let added = &app.display_messages[before..];
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(
            added[0]
                .content
                .starts_with("✓ Usage limit reached. Switched to model: gpt-5.4"),
            "{}",
            added[0].content
        );
        assert!(added[0].content.ends_with(". Retrying."));
        assert!(!added[0].content.contains('\n'));
        let last = app.display_messages.last().expect("display message");
        assert!(!last.content.contains("cross_provider_failover"));
        assert!(last.content.lines().count() <= 2);
        assert!(
            !app.display_messages
                .iter()
                .any(|message| message.content.starts_with("↪ Switching to")),
            "countdown line should be dropped once the switch happens"
        );
    });
}

#[test]
fn test_first_failure_immediate_switch_and_manual_safety() {
    for (mode, enabled, reason, immediate) in [
        ("countdown", true, "OAuth usage exhausted", true),
        ("countdown", false, "OAuth usage exhausted", false),
        ("manual", true, "OAuth usage exhausted", false),
        // The first automatic switch is instant for any failure (1cf6c1402).
        (
            "countdown",
            true,
            "429 rate_limit_error: This request would exceed your account's rate limit. Please try again later.",
            true,
        ),
    ] {
        with_temp_jcode_home(|| {
            write_test_config(&format!(
                "[provider]\ncross_provider_failover = \"{mode}\"\nexhausted_usage_immediate_failover = {enabled}\n"
            ));
            let (mut app, active) = create_switchable_test_app("claude");
            app.handle_turn_error(failover_error_message(
                &crate::provider::ProviderFailoverPrompt {
                    from_provider: "claude".into(),
                    from_label: "Anthropic".into(),
                    to_provider: "openai".into(),
                    to_label: "OpenAI".into(),
                    target_route: Some("openai-oauth@openai-fox:gpt-5.4".into()),
                    reason: reason.into(),
                    estimated_input_chars: 400,
                    estimated_input_tokens: 100,
                },
            ));
            assert_eq!(
                active.lock().unwrap().as_str(),
                if immediate { "openai" } else { "claude" }
            );
            assert_eq!(app.pending_turn, immediate);
            assert_eq!(
                app.pending_provider_failover.is_some(),
                !immediate && mode == "countdown"
            );
        });
    }
}

/// A new session must start with auto-poke off when the config says so, and
/// `/poke on` must still be able to turn it back on for that session (#664).
///
/// The point of the feature is that the setting survives a restart, so
/// asserting only the config value would miss the actual bug: the session
/// default was a hardcoded `true` that ignored config entirely.
#[test]
fn auto_poke_config_sets_the_session_default_and_poke_on_still_overrides() {
    with_temp_jcode_home(|| {
        let mut cfg = crate::config::Config::load();
        cfg.features.auto_poke = false;
        cfg.save().expect("save auto_poke = false");
        crate::config::invalidate_config_cache();

        let mut app = create_test_app();
        assert!(
            !app.auto_poke_incomplete_todos,
            "a new session must honour features.auto_poke = false"
        );

        // The session-scoped override must still win.
        super::super::commands::activate_auto_poke_local(&mut app);
        assert!(
            app.auto_poke_incomplete_todos,
            "/poke on must still re-enable auto-poke for the running session"
        );
    });
}

/// The default is unchanged for everyone who does not opt out.
#[test]
fn auto_poke_defaults_on_when_config_does_not_disable_it() {
    with_temp_jcode_home(|| {
        crate::config::invalidate_config_cache();
        let app = create_test_app();
        assert!(
            app.auto_poke_incomplete_todos,
            "auto-poke must stay on by default"
        );
    });
}
