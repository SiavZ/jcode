// Purpose: Initiate login or apply a selected model and reasoning level.
// Invariants: Distinguish pending remote switches from local provider changes and report rejected levels.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
use super::*;

impl App {
    /// Start the provider's login when an unavailable `/model` route only
    /// lacks credentials. Returns false when it is unavailable for another reason.
    pub(super) fn start_login_for_logged_out_model_route(
        &mut self,
        model_name: &str,
        route: &PickerOption,
    ) -> bool {
        if !crate::tui::app::model_context::route_detail_needs_login(&route.detail) {
            return false;
        }
        let Some(descriptor) =
            crate::provider_catalog::resolve_login_provider_loose(&route.provider)
        else {
            return false;
        };
        // Close the picker so the login flow and explanation are visible.
        self.inline_interactive_state = None;
        self.push_display_message(DisplayMessage::system(format!(
            "{} is not logged in, so {} can't be used yet. Starting {} login…",
            route.provider, model_name, descriptor.display_name
        )));
        self.set_status_notice(format!("{} not logged in · starting login", route.provider));
        self.start_login_provider(descriptor);
        true
    }

    /// Switch to the picked model row, applying `effort` (the level chosen
    /// in the reasoning step) with it. Local sessions set it on the provider,
    /// remote ones stage it so the dispatcher forwards it after the switch.
    pub(super) fn apply_model_picker_choice(&mut self, entry: PickerEntry, effort: Option<String>) {
        let Some(route) = entry.options.get(entry.selected_option) else {
            return;
        };
        // The choice is made: a route load still running for this picker
        // must not reopen the list over the confirmed selection.
        self.pending_model_picker_load = None;
        self.model_picker_load_request_id = self.model_picker_load_request_id.wrapping_add(1);
        let effort_suffix = effort
            .as_deref()
            .map(|effort| format!(" ({})", reasoning_effort_picker_label(effort)))
            .unwrap_or_default();
        if !route.available {
            if self.start_login_for_logged_out_model_route(&entry.name, route) {
                return;
            }
            self.push_display_message(DisplayMessage::error(
                crate::tui::app::model_context::unavailable_model_route_message(
                    &entry.name,
                    &route.provider,
                    &route.detail,
                    self.is_remote,
                ),
            ));
            self.set_status_notice("Model unavailable");
            return;
        }

        let bare_name = model_entry_base_name(&entry);
        let spec = if crate::provider::ModelRouteApiMethod::parse(&route.api_method).is_openrouter()
            && route.provider == "auto"
        {
            openrouter_route_model_id(&bare_name)
        } else {
            picker_route_model_spec(&entry, route)
        };
        let route_selection = picker_route_selection(&entry, route);

        self.note_client_action(crate::serverless::gateway::client_view::Action::ModelSelected);
        record_model_picker_selection(&bare_name, route);
        let method_label =
            crate::provider::ModelRouteApiMethod::parse(&route.api_method).display_label();
        // Placeholder routes ("remote-catalog"/"current") are
        // catalog-refresh stand-ins, not real provider routes:
        // surfacing them produced confusing notices like
        // "Model → x via Claude (remote-catalog) · refreshing
        // route details…" right before the real switch
        // confirmation. Show just the model in that case.
        let placeholder_route = placeholder_routes::is_placeholder_route_method(&route.api_method);
        let notice = if placeholder_route {
            format!("Model → {}{}", entry.name, effort_suffix)
        } else {
            format!(
                "Model → {} via {} ({})",
                entry.name, route.provider, method_label
            )
        };
        let route_detail = if placeholder_route {
            String::new()
        } else {
            route.detail.trim().to_string()
        };

        // Record exactly which model spec + route the user chose
        // and how it will be applied. Pairs with the server-side
        // model-switch logs so we can trace a `/model` choice all
        // the way to the provider endpoint that ends up serving it
        // (issues #292/#278: switch routes to wrong endpoint).
        crate::logging::event_info(
            "model_picker_select",
            vec![
                ("entry", entry.name.clone()),
                ("spec", spec.clone()),
                ("provider", route.provider.clone()),
                ("api_method", route.api_method.clone()),
                ("route_provider", route_selection.provider_label.clone()),
                ("route_model", route_selection.model.clone()),
                ("route_api_method", route_selection.api_method.clone()),
                (
                    "effort",
                    effort.clone().unwrap_or_else(|| "none".to_string()),
                ),
                ("remote", self.is_remote.to_string()),
            ],
        );

        if self.is_remote {
            self.inline_interactive_state = None;
            self.upstream_provider = None;
            self.status_detail = None;
            // Track the chosen method client-side so post-error
            // fallback picks know which credential path the
            // active route uses (remote sessions have no other
            // route bookkeeping).
            self.session.pin_route(route_selection.api_method.clone());
            self.pending_route_selection = Some(route_selection);
            self.pending_model_switch = Some(spec);
            // In remote mode `self.provider` is a local
            // stand-in, so applying the picked level to it does
            // not reach the server. Stage it so the remote
            // dispatcher forwards it right after the model
            // switch; otherwise the server keeps its configured
            // default (low) and silently runs e.g. gpt-5.5
            // picked at high at low effort (issue #427).
            self.pending_reasoning_effort = effort.clone();
        } else {
            match self.provider.set_route_selection(&route_selection) {
                Ok(()) => {
                    self.inline_interactive_state = None;
                    self.session.pin_route(route_selection.api_method.clone());
                    let active_model = self.finalize_model_switch(&spec);
                    crate::logging::event_info(
                        "model_picker_select_applied",
                        vec![
                            ("spec", spec.clone()),
                            ("active_model", active_model),
                            ("provider", self.provider.name().to_string()),
                            ("api_method", route_selection.api_method.clone()),
                        ],
                    );
                }
                Err(error) => {
                    crate::logging::event_error(
                        "model_picker_select_failed",
                        vec![
                            ("spec", spec.clone()),
                            ("provider", route.provider.clone()),
                            ("api_method", route_selection.api_method.clone()),
                            ("error", error.to_string()),
                        ],
                    );
                    self.push_display_message(DisplayMessage::error(
                        crate::tui::app::model_context::model_switch_failure_message(
                            &error.to_string(),
                            self.is_remote,
                        ),
                    ));
                    self.set_status_notice("Model switch failed");
                    return;
                }
            }
        }
        if let Some(effort) = effort.as_deref()
            && !self.is_remote
            && let Err(error) = self.provider.set_reasoning_effort(effort)
        {
            self.push_display_message(DisplayMessage::error(format!(
                "Switched to {}, but reasoning level `{}` was not applied: {}",
                entry.name, effort, error
            )));
            self.set_status_notice(format!("Model → {} · level unchanged", entry.name));
            self.onboarding_after_model_select();
            return;
        }
        if !route_detail.is_empty() {
            self.push_display_message(DisplayMessage::system(format!(
                "{}\n{}",
                notice, route_detail
            )));
        }
        self.set_status_notice(if route_detail.is_empty() {
            notice
        } else {
            format!("{} · {}", notice, route_detail)
        });
        // First-run onboarding: a model choice advances the flow.
        self.onboarding_after_model_select();
    }
}
