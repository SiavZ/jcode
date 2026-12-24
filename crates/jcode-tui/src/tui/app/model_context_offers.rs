// Purpose: Capture retry input and apply an accepted fallback or guardrail reroute.
// Invariants: Keep image and reminder ownership through remote route confirmation and avoid offering the current reroute model.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/keybind.rs
use super::super::FallbackResendPayload;
use super::*;

/// Reroute target offered after a provider guardrail/refusal stop. Guardrail
/// refusals are model-side policy stops, so retrying the same model rarely
/// helps; hopping to the strongest Anthropic route often does.
const GUARDRAIL_REROUTE_MODEL: &str = "claude-opus-4-8";

impl App {
    pub(super) fn handle_provider_failover_prompt(
        &mut self,
        prompt: crate::provider::ProviderFailoverPrompt,
    ) {
        // The provider already exhausted its usable accounts. Do not let todo
        // pokes or held retries resend on the same unavailable route while a
        // manual switch or configured countdown awaits a decision.
        super::super::commands::disable_auto_poke(self);
        self.overnight_auto_poke = None;
        let remote_resend = if self.is_remote {
            self.rate_limit_pending_message
                .as_ref()
                .map(|pending| FallbackResendPayload {
                    retry_attempts: pending.retry_attempts,
                    content: pending.content.clone(),
                    images: pending.images.clone(),
                    is_system: pending.is_system,
                    auto_retry: pending.auto_retry,
                    system_reminder: pending.system_reminder.clone(),
                    raw_input: self.last_submitted_input.clone(),
                })
        } else {
            None
        };
        self.handle_provider_failover_prompt_with_payload(prompt, remote_resend);
    }

    /// After a provider turn error, compute the next best available route and, if
    /// one exists, arm an interactive offer the user can accept with a keypress to
    /// switch and resend. Returns true when an offer was armed.
    ///
    /// Retryable failures first consider automatic pool-approved account routes
    /// when countdown mode is enabled. If no eligible automatic route exists,
    /// preserve an unrestricted manual offer, including another auth method on
    /// the same provider.
    ///
    /// Works in both local and remote sessions. Remote offers capture the failed
    /// turn's payload (from the pending retry slot) so accepting the offer can
    /// resend it after the server confirms the route switch; callers must arm the
    /// offer *before* clearing the pending retry state.
    pub(in crate::tui::app) fn offer_fallback_after_error(&mut self, error: &str) -> bool {
        // Remote sessions resend through the server: capture the failed turn's
        // payload from the pending retry slot while it is still populated.
        let remote_resend = if self.is_remote {
            self.rate_limit_pending_message
                .as_ref()
                .map(|pending| FallbackResendPayload {
                    retry_attempts: pending.retry_attempts,
                    content: pending.content.clone(),
                    images: pending.images.clone(),
                    is_system: pending.is_system,
                    auto_retry: pending.auto_retry,
                    system_reminder: pending.system_reminder.clone(),
                    raw_input: self.last_submitted_input.clone(),
                })
        } else {
            None
        };
        self.offer_fallback_after_error_with_payload(error, remote_resend)
    }

    /// Whether `model` already is the guardrail reroute target
    /// (`claude-opus-4-8`), tolerating case, `[1m]` suffixes, and dated ids.
    fn is_guardrail_reroute_model(model: &str) -> bool {
        let canonical = jcode_provider_core::model_id::canonical(model);
        jcode_provider_core::model_id::strip_date_suffix(&canonical) == GUARDRAIL_REROUTE_MODEL
    }

    /// Pick the best available `claude-opus-4-8` route for a guardrail
    /// reroute: native Anthropic OAuth first, then Anthropic API key, then any
    /// other route (aggregators) in catalog order.
    fn pick_guardrail_reroute_route(
        routes: &[crate::provider::ModelRoute],
    ) -> Option<&crate::provider::ModelRoute> {
        let mut best: Option<(&crate::provider::ModelRoute, u8)> = None;
        for route in routes {
            if !route.available || !Self::is_guardrail_reroute_model(&route.model) {
                continue;
            }
            let tier = match crate::provider::ModelRouteApiMethod::parse(&route.api_method) {
                crate::provider::ModelRouteApiMethod::ClaudeOAuth => 0,
                crate::provider::ModelRouteApiMethod::AnthropicApiKey => 1,
                _ => 2,
            };
            if best.is_none_or(|(_, best_tier)| tier < best_tier) {
                best = Some((route, tier));
            }
        }
        best.map(|(route, _)| route)
    }

    /// After a provider guardrail/refusal stop, arm a one-keypress offer to
    /// reroute to the strongest Anthropic route (`claude-opus-4-8`) and resend
    /// the refused request. Guardrail stops are model-side policy refusals:
    /// retrying the same model usually refuses again, while a stronger model
    /// often handles the same legitimate request. Returns true when an offer
    /// was armed (the offer sets its own status notice).
    pub(in crate::tui::app) fn offer_guardrail_reroute(&mut self) -> bool {
        // Never compete with the automatic countdown switcher or an offer
        // already armed by the error path.
        if self.pending_provider_failover.is_some() || self.pending_fallback_offer.is_some() {
            return false;
        }
        let current_model = self.current_model_for_fallback();
        // Already on the reroute target: nothing stronger to offer.
        if Self::is_guardrail_reroute_model(&current_model) {
            return false;
        }
        let routes = self.fallback_candidate_routes();
        let Some(route) = Self::pick_guardrail_reroute_route(&routes).cloned() else {
            return false;
        };

        // Capture the refused turn's payload so accepting the offer can
        // resend it after the route switch (remote sessions resend through
        // the server; local sessions resend via pending_turn).
        let remote_resend = if self.is_remote {
            self.rate_limit_pending_message
                .as_ref()
                .map(|pending| FallbackResendPayload {
                    retry_attempts: pending.retry_attempts,
                    content: pending.content.clone(),
                    images: pending.images.clone(),
                    is_system: pending.is_system,
                    auto_retry: pending.auto_retry,
                    system_reminder: pending.system_reminder.clone(),
                    raw_input: self.last_submitted_input.clone(),
                })
        } else {
            None
        };

        let target_label = Self::describe_route(&route);
        let current_provider = self.current_provider_label_for_fallback();
        let current_api_method = self.current_route_api_method().unwrap_or_default();
        let from_method = crate::provider::ModelRouteApiMethod::parse(&current_api_method);
        let from_label = if current_api_method.is_empty() {
            format!("{} ({})", current_model, current_provider)
        } else {
            format!(
                "{} ({} via {})",
                current_model,
                current_provider,
                from_method.display_label()
            )
        };

        let key_label = crate::tui::keybind::fallback_switch_key_label();
        self.push_display_message(DisplayMessage::system(format!(
            "↪ Reroute available: press {} to switch to {} and resend this request.\n\nGuardrail refusals are model-side; a stronger model often handles the same request (was {}).",
            key_label, target_label, from_label,
        )));
        self.set_status_notice(format!("Press {} to reroute to {}", key_label, route.model));
        self.pending_fallback_offer = Some(super::super::PendingFallbackOffer {
            selection: crate::provider::RouteSelection::from_model_route(&route),
            target_label,
            from_label,
            remote_resend,
        });
        true
    }

    /// Local mode: run a turn that hit its Claude Code limit on the next ready
    /// instance. Returns true when the turn is staged to run there.
    pub(in crate::tui::app) fn switch_claude_code_account(&mut self, error: &str) -> bool {
        if !matches!(self.provider.name(), "Claude Code" | "claude-code")
            || crate::config::Config::load()
                .provider
                .cross_provider_failover
                != crate::config::CrossProviderFailoverMode::Countdown
            || jcode_provider_core::classify_account_usage_limit(error).is_none()
            || self.automatic_failover_targets.len() >= usize::from(Self::AUTO_RETRY_MAX_ATTEMPTS)
        {
            return false;
        }
        let Some((route, selection)) = crate::provider::claude_code_failover_route(
            self.provider.as_ref(),
            &self.provider.model_routes(),
            error,
            self.window_account_failover
                .or(self.session.account_failover),
        ) else {
            return false;
        };
        self.push_display_message(DisplayMessage::error(Self::compact_provider_failure(error)));
        self.automatic_failover_targets
            .push(super::super::AutomaticFailoverAttempt {
                exhausted_account: None,
                target: selection.routed_model_spec(),
            });
        self.pending_fallback_offer = Some(super::super::PendingFallbackOffer {
            selection,
            target_label: Self::describe_route(&route),
            from_label: self.current_provider_label_for_fallback(),
            remote_resend: None,
        });
        self.apply_pending_fallback_offer();
        self.pending_turn
    }

    /// Apply the armed fallback offer: switch to the alternative route and resend
    /// the failed turn. Returns true when an offer was present and consumed.
    ///
    /// Local sessions switch the provider route directly and queue a local
    /// resend. Remote sessions stage the route selection for the remote
    /// dispatcher (which sends `SetRoute` to the server) and stage the failed
    /// payload for resend once the server confirms the switch.
    pub(in crate::tui::app) fn apply_pending_fallback_offer(&mut self) -> bool {
        let Some(offer) = self.pending_fallback_offer.take() else {
            return false;
        };

        if self.is_remote {
            self.upstream_provider = None;
            self.status_detail = None;
            // Route metadata changes only after the server confirms the
            // selection. A rejected switch must leave the active route intact.
            self.pending_route_selection = Some(offer.selection);
            self.pending_fallback_resend = offer.remote_resend.map(|mut payload| {
                // An explicit user action starts a fresh retry budget.
                payload.retry_attempts = 0;
                payload
            });
            self.push_display_message(DisplayMessage::system(format!(
                "↪ Switching to {} and resending (was {}).",
                offer.target_label, offer.from_label,
            )));
            self.set_status_notice(format!("Switching → {} (will retry)", offer.target_label));
            return true;
        }

        match self.provider.set_route_selection(&offer.selection) {
            Ok(()) => {
                let spec = offer.selection.routed_model_spec();
                self.session.pin_route(offer.selection.api_method.clone());
                let active_model = self.finalize_model_switch(&spec);
                self.push_display_message(DisplayMessage::system(format!(
                    "↪ Switched to {} and resending (was {}).",
                    offer.target_label, offer.from_label,
                )));
                self.set_status_notice(format!("Switched → {} (retrying)", active_model));
                self.withdraw_restored_failed_input_on_resume();
                self.pending_turn = true;
                true
            }
            Err(error) => {
                self.pending_turn = false;
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to switch to {}: {}",
                    offer.target_label, error
                )));
                self.set_status_notice("Fallback switch failed");
                true
            }
        }
    }
}
