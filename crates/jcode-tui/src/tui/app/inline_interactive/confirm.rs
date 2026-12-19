// Purpose: Dispatch Enter for the selected route, account, login or agent action.
// Invariants: Enforce SSH action restrictions and route availability before committing a choice.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
use super::*;

impl App {
    pub(super) fn confirm_inline_picker_selection(&mut self) -> Result<()> {
        let Some(ref mut picker) = self.inline_interactive_state else {
            return Ok(());
        };
        if picker.filtered.is_empty() {
            return Ok(());
        }
        let idx = picker.filtered[picker.selected];
        let entry = picker.entries[idx].clone();

        if crate::tui::is_ssh_remote()
            && !matches!(
                entry.action,
                PickerAction::Model
                    | PickerAction::Account(AccountPickerAction::Switch { .. })
                    | PickerAction::Usage { .. }
                    | PickerAction::RemoteLogin { .. }
                    | PickerAction::RemoteImportDecision { .. }
            )
        {
            self.inline_interactive_state = None;
            super::super::commands_dispatch::ssh_local_action_blocked(
                self,
                "Local account or agent-model picker",
            );
            return Ok(());
        }

        if matches!(entry.action, PickerAction::Model) {
            if picker.column == 0 && entry.options.len() > 1 {
                picker.column = 1;
                return Ok(());
            }
            if picker.column == 1 {
                picker.column = picker.max_navigable_column();
                return Ok(());
            }
        }

        let route = &entry.options[entry.selected_option];

        if !route.available {
            let detail = if route.detail.is_empty() {
                "not available".to_string()
            } else {
                route.detail.clone()
            };
            if matches!(entry.action, PickerAction::Model) {
                if self.start_login_for_logged_out_model_route(&entry.name, route) {
                    return Ok(());
                }
                self.set_status_notice(format!(
                    "{} unavailable: {} · choose another model or route",
                    entry.name, detail
                ));
            } else if matches!(entry.action, PickerAction::AgentProfileChoice(_)) {
                self.set_status_notice(format!("{} - {}", entry.name, detail));
            } else {
                self.inline_interactive_state = None;
                self.set_status_notice(format!("{} - {}", entry.name, detail));
            }
            return Ok(());
        }

        match entry.action {
            PickerAction::AgentProfiles
            | PickerAction::AgentProfileChoice(_)
            | PickerAction::AgentProfileSource(_)
            | PickerAction::AgentProfileApply(_)
            | PickerAction::AgentProfileCancel => {
                // Remote key handling owns discovery and application. Never
                // apply instructions from the local session snapshot.
                self.inline_interactive_state = None;
                self.set_status_notice("Instruction profiles require a connected jcode server");
            }
            PickerAction::Account(selection) => {
                self.inline_interactive_state = None;
                self.handle_account_picker_selection(selection);
            }
            PickerAction::Login(provider) => {
                self.inline_interactive_state = None;
                self.start_login_provider(provider);
            }
            PickerAction::AutoApiKey => {
                self.inline_interactive_state = None;
                self.start_auto_api_key_login();
            }
            PickerAction::ExpandLoginProviders => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    let target_row = picker.selected;
                    picker.entries.retain(|entry| {
                        !matches!(entry.action, PickerAction::ExpandLoginProviders)
                    });
                    picker.preview = false;
                    picker.column = 0;
                    Self::apply_inline_interactive_filter(picker);
                    if !picker.filtered.is_empty() {
                        picker.selected = target_row.min(picker.filtered.len() - 1);
                    }
                }
            }
            PickerAction::RemoteLogin { provider, import } => {
                self.inline_interactive_state = None;
                self.select_ssh_login_action(provider, import);
            }
            PickerAction::RemoteImportDecision { accept } => {
                self.select_ssh_import_decision(accept);
            }
            PickerAction::Logout(provider) => {
                self.inline_interactive_state = None;
                self.start_logout_provider(provider);
            }
            PickerAction::LogoutAll => {
                self.inline_interactive_state = None;
                self.start_logout_all();
            }
            PickerAction::Usage {
                title,
                subtitle,
                status,
                detail_lines,
                ..
            } => {
                self.inline_interactive_state = None;
                let mut content = vec![format!("# {}", title), subtitle];
                content.push(format!("status: {}", status.label_for_display()));
                content.extend(detail_lines);
                self.push_display_message(DisplayMessage::usage(content.join("\n")));
                self.set_status_notice(format!("Usage → {}", title));
            }
            PickerAction::AgentTarget(target) => {
                self.open_agent_model_picker(target);
            }
            PickerAction::AgentModelChoice {
                target,
                clear_override,
            } => {
                self.inline_interactive_state = None;
                let spec = (!clear_override).then(|| model_entry_saved_spec(&entry));
                let result = if self.is_remote {
                    // The server owns both scopes in remote mode: global
                    // defaults go to its config, not this client's. Only
                    // AgentModelsChanged confirms persistence. Generic Ack
                    // is sent by the server before request dispatch.
                    self.set_status_notice(if self.agent_models_global_scope {
                        "Applying agent model [global]…"
                    } else {
                        "Applying agent model [session]…"
                    });
                    return Ok(());
                } else if self.agent_models_global_scope {
                    save_agent_model_override(target, spec.as_deref())
                } else {
                    self.session
                        .set_agent_model_override(agent_model_target_slug(target), spec)
                        .and_then(|()| self.session.save_prepared())
                };
                match result {
                    Ok(()) => {
                        let label = format!(
                            "{} [{}]",
                            agent_model_target_label(target),
                            if self.agent_models_global_scope {
                                "global"
                            } else {
                                "session"
                            }
                        );
                        if clear_override {
                            self.push_display_message(DisplayMessage::system(format!(
                                "{} model override cleared. Using default `{}`.",
                                label,
                                agent_model_default_summary(target, self)
                            )));
                            self.set_status_notice(format!("{} model: inherit", label));
                        } else {
                            let spec = model_entry_saved_spec(&entry);
                            self.push_display_message(DisplayMessage::system(format!(
                                "Saved {} model override: `{}`.",
                                label, spec
                            )));
                            self.set_status_notice(format!("{} model → {}", label, spec));
                        }
                    }
                    Err(error) => {
                        self.push_display_message(DisplayMessage::error(format!(
                            "Failed to save {} model override: {}",
                            agent_model_target_label(target),
                            error
                        )));
                        self.set_status_notice("Agent model save failed");
                    }
                }
            }
            PickerAction::SubagentModelChoice { inherit } => {
                self.inline_interactive_state = None;
                if inherit {
                    self.session.subagent_model = None;
                    self.set_status_notice("Subagent model: inherit");
                    self.push_display_message(DisplayMessage::system(format!(
                        "Subagent model reset to inherit the current model ({}).",
                        self.provider.model()
                    )));
                } else {
                    let spec = model_entry_saved_spec(&entry);
                    self.session.subagent_model = Some(spec.clone());
                    self.set_status_notice(format!("Subagent model → {}", spec));
                    self.push_display_message(DisplayMessage::system(format!(
                        "Subagent model pinned to {} for this session.",
                        spec
                    )));
                }
                let _ = self.session.save();
            }
            PickerAction::Model => {
                // A route with a reasoning ladder asks for the level
                // first. Others switch at once.
                if model_route_effort_levels(&model_entry_base_name(&entry), route).is_empty() {
                    self.apply_model_picker_choice(entry, None);
                } else {
                    self.open_model_effort_step(false);
                }
            }
        }
        Ok(())
    }
}
