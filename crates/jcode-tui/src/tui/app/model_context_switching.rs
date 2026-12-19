// Purpose: Cycle selectable models, reasoning levels and local speed tiers.
// Invariants: Use remote effort hints before history settles and update the picker only after a successful change.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/service_tier.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// └── crates/jcode-tui/src/tui/ui_prepare.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn cycle_model(&mut self, direction: i8) {
        let models = self.provider.available_models_for_switching();
        if models.is_empty() {
            self.push_display_message(DisplayMessage::error(
                "Model switching is not available for this provider.",
            ));
            self.set_status_notice("Model switching not available");
            return;
        }

        let current = self.provider.model();
        let current_index = models.iter().position(|m| *m == current).unwrap_or(0);

        let len = models.len();
        let next_index = if direction >= 0 {
            (current_index + 1) % len
        } else {
            (current_index + len - 1) % len
        };
        let next_model = models[next_index].clone();

        match self.provider.set_model(&next_model) {
            Ok(()) => {
                self.finalize_model_switch(&next_model);
                let auth_suffix = switched_model_account_suffix(
                    self.provider.active_auth_method_label(),
                    self.provider.active_oauth_account_email().as_deref(),
                );
                self.push_display_message(DisplayMessage::system(format!(
                    "✓ Switched to model: {}{}",
                    next_model, auth_suffix
                )));
                self.set_status_notice(format!("Model → {}", next_model));
            }
            Err(e) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to switch model: {}",
                    e
                )));
                self.set_status_notice("Model switch failed");
            }
        }
    }

    pub(in crate::tui::app) fn cycle_effort(&mut self, direction: i8) {
        // Remote/self-dev sessions infer the level list from provider+model (the
        // same source the model picker uses), since `self.provider` is a local
        // stand-in. Local sessions read the real provider. This keeps the cycle
        // and the picker consistent. Orchestration remains an explicit choice.
        let efforts = if self.is_remote {
            self.remote_available_efforts()
        } else {
            self.provider.available_efforts()
        };
        let current = if self.is_remote {
            self.remote_reasoning_effort_hint()
        } else {
            self.provider.reasoning_effort()
        };
        let Some(next_index) =
            super::super::helpers::cycled_effort_index(&efforts, current.as_deref(), direction)
        else {
            self.set_status_notice("Reasoning effort not available for this provider");
            return;
        };
        let len = efforts.len();

        let next_effort = efforts[next_index];
        if Some(next_effort.to_string()) == current {
            let label = effort_display_label(next_effort);
            self.set_status_notice(format!(
                "Effort: {} (already at {})",
                label,
                if direction > 0 { "max" } else { "min" }
            ));
            return;
        }

        let prev_model = self.provider.model();
        match self.provider.set_reasoning_effort(next_effort) {
            Ok(()) => {
                let new_model = self.provider.model();
                if new_model != prev_model {
                    self.session.model = Some(new_model);
                    self.invalidate_model_picker_cache();
                    crate::tui::ui::prepare::invalidate_header_prep_cache();
                }
                let label = effort_display_label(next_effort);
                let bar = effort_bar(next_index, len);
                self.set_status_notice(format!("Effort: {} {}", label, bar));
            }
            Err(e) => {
                self.set_status_notice(format!("Effort switch failed: {}", e));
            }
        }
    }

    /// Step the speed tier (Standard -> Fast -> Ultrafast) for a local session.
    pub(in crate::tui::app) fn cycle_speed_tier(&mut self, direction: i8) {
        let provider_name = self.provider.name().to_string();
        let model = self.provider.model();
        let available = self.provider.available_service_tiers();
        let ladder = jcode_provider_core::service_tier::speed_tier_ladder_with_capabilities(
            Some(&provider_name),
            Some(&model),
            Some(&available),
        );
        let current = self.provider.service_tier();
        let Some((index, next, at_end)) = jcode_provider_core::service_tier::step_speed_tier(
            &ladder,
            current.as_deref(),
            direction,
        ) else {
            self.set_status_notice("Speed tiers not available for this model");
            return;
        };
        if at_end {
            self.set_status_notice(speed_tier_notice(
                next,
                index,
                ladder.len(),
                Some(direction),
            ));
            return;
        }
        match self.provider.set_service_tier(next) {
            Ok(()) => {
                let applied = self.provider.service_tier();
                let applied =
                    jcode_provider_core::service_tier::canonical_speed_tier(applied.as_deref());
                let index = ladder.iter().position(|t| *t == applied).unwrap_or(index);
                let mut notice = speed_tier_notice(applied, index, ladder.len(), None);
                if self.is_processing {
                    notice.push_str(" (next request)");
                }
                self.set_status_notice(notice);
            }
            Err(e) => self.set_status_notice(format!("Speed switch failed: {}", e)),
        }
    }
}
