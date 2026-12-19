// Purpose: Handle level selection for switching or saving the default model.
// Invariants: Keep the model list intact on escape and report persistence errors without claiming success.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
use super::*;

impl App {
    /// The save-default key on a model row. A route with a reasoning ladder
    /// opens the level step first so the default is saved with a level;
    /// other routes save the model at once.
    pub(super) fn model_picker_save_default_key(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Saving a default model")
        {
            return;
        }
        let Some(picker) = self.inline_interactive_state.as_ref() else {
            return;
        };
        if !picker_is_runtime_model_picker(picker) {
            return;
        }
        let Some(idx) = picker.selected_entry_index() else {
            return;
        };
        let entry = &picker.entries[idx];
        if !matches!(entry.action, PickerAction::Model) {
            return;
        }
        if let Some(route) = entry.active_option()
            && !route.available
        {
            let detail = if route.detail.trim().is_empty() {
                "not available"
            } else {
                route.detail.as_str()
            };
            self.set_status_notice(format!(
                "{} unavailable: {} · choose another model or route",
                entry.name, detail
            ));
            return;
        }
        let has_levels = entry
            .active_option()
            .is_some_and(|route| !model_route_effort_levels(&entry.name, route).is_empty());
        if has_levels {
            self.open_model_effort_step(true);
        } else {
            let entry = entry.clone();
            self.save_model_picker_default(idx, &entry, None);
        }
    }

    /// Save `entry` (row `idx` of the open model list) as the default model,
    /// with `effort` as the saved reasoning level of its provider family.
    pub(super) fn save_model_picker_default(
        &mut self,
        idx: usize,
        entry: &PickerEntry,
        effort: Option<&str>,
    ) {
        let bare_name = model_entry_base_name(entry);
        let (model_spec, provider_key) = if let Some(r) = entry.active_option() {
            let selection = crate::provider::MultiProvider::default_model_selection_from_route(
                &bare_name,
                &r.api_method,
                &r.provider,
            );
            (selection.model_spec, selection.provider_key)
        } else {
            (bare_name.clone(), None)
        };
        let mut effort_suffix = effort
            .map(|effort| format!(" ({})", reasoning_effort_picker_label(effort)))
            .unwrap_or_default();

        match crate::config::Config::set_default_model(Some(&model_spec), provider_key.as_deref()) {
            Ok(()) => {
                // Persist the level picked in the reasoning step so the
                // default survives restarts with its effort (issue #675).
                if let Some(effort) = effort {
                    match persist_default_reasoning_effort(
                        crate::config::config(),
                        provider_key.as_deref(),
                        &bare_name,
                        effort,
                    ) {
                        Some(Ok(())) => {}
                        Some(Err(e)) => {
                            effort_suffix.clear();
                            self.push_display_message(DisplayMessage::error(format!(
                                "Saved default model, but failed to save effort: {}",
                                e
                            )));
                        }
                        None => {
                            effort_suffix.clear();
                            self.push_display_message(DisplayMessage::system(format!(
                                "Saved default model, but reasoning defaults are not supported for {}.",
                                provider_key.as_deref().unwrap_or("this provider")
                            )));
                        }
                    }
                }
                self.invalidate_model_picker_cache();
                if let Some(ref mut picker) = self.inline_interactive_state {
                    for entry in &mut picker.entries {
                        entry.is_default = false;
                    }
                    if let Some(entry) = picker.entries.get_mut(idx) {
                        entry.is_default = true;
                    }
                }
                self.push_display_message(DisplayMessage::system(format!(
                    "Saved default model: {}{} via {}. This affects future sessions.",
                    model_spec,
                    effort_suffix,
                    provider_key.as_deref().unwrap_or("auto")
                )));
                self.set_status_notice(format!(
                    "Default → {}{} via {}",
                    model_spec,
                    effort_suffix,
                    provider_key.as_deref().unwrap_or("auto")
                ))
            }
            Err(e) => self.set_status_notice(format!("Failed to save default: {}", e)),
        }
    }

    /// Replace the model list with the reasoning-level step for the selected
    /// row. The list is kept inside the step so Esc returns to it as it was.
    /// With `save_default`, confirming saves model + level as the default
    /// instead of switching.
    pub(in crate::tui::app) fn open_model_effort_step(&mut self, save_default: bool) {
        let current_model = if self.is_remote {
            self.remote_provider_model.clone().unwrap_or_default()
        } else {
            self.provider.model()
        };
        let current_effort = if self.is_remote {
            self.remote_reasoning_effort.clone()
        } else {
            self.provider.reasoning_effort()
        };
        let Some(mut parent) = self.inline_interactive_state.take() else {
            return;
        };
        let Some(model) = parent.selected_entry().cloned() else {
            self.inline_interactive_state = Some(parent);
            return;
        };
        let Some(route) = model.active_option().cloned() else {
            self.inline_interactive_state = Some(parent);
            return;
        };
        let levels = model_route_effort_levels(&model.name, &route);
        // The session's level belongs to the route it runs on. Another route
        // of the same model is a different choice and starts on the saved
        // level. Match by name only when no row knows the current route
        // (for example a names-only remote catalog).
        let any_row_is_current = parent.entries.iter().any(|entry| entry.is_current);
        let current_transport_unknown = self
            .current_route_api_method()
            .as_deref()
            .is_none_or(placeholder_routes::is_placeholder_route_method);
        let is_current_model = model.is_current
            || (!any_row_is_current && current_transport_unknown && model.name == current_model);
        let current_effort = current_effort.filter(|_| is_current_model);
        let saved_effort = saved_default_reasoning_effort(&model.name, &route);
        let selected = model_effort_step_preselection(
            &levels,
            current_effort.as_deref(),
            saved_effort.as_deref(),
        );

        let entries: Vec<PickerEntry> = levels
            .iter()
            .map(|effort| PickerEntry {
                // ChatGPT web levels keep ChatGPT's names (Light, Extra High, Pro).
                name: (route.api_method == "chatgpt-web")
                    .then(|| super::super::chatgpt_web_effort_label(&model.name, effort))
                    .flatten()
                    .unwrap_or_else(|| reasoning_effort_picker_label(effort).to_string()),
                options: Vec::new(),
                action: PickerAction::Model,
                selected_option: 0,
                is_current: current_effort.as_deref() == Some(*effort),
                is_default: false,
                is_favorite: false,
                recommended: *effort == "high",
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: Some((*effort).to_string()),
            })
            .collect();

        // The typed `/model …` text belonged to the list's preview. The step
        // is focused, and Esc goes back to a focused list with that filter.
        if parent.preview {
            parent.preview = false;
            self.input.clear();
            self.cursor_pos = 0;
        }
        self.inline_interactive_state = Some(InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entries.len()).collect(),
            entries,
            selected,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: Some(Box::new(crate::tui::ModelEffortStep {
                model,
                parent,
                save_default,
                parent_needs_refresh: false,
            })),
        });
    }

    /// Keys while the reasoning-level step is open: move, confirm, go back.
    pub(super) fn handle_model_effort_step_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let Some(picker) = self.inline_interactive_state.as_mut() else {
            return;
        };
        let last = picker.filtered.len().saturating_sub(1);
        let mut refresh_parent = false;
        match code {
            KeyCode::Esc => {
                if let Some(step) = picker.effort_step.take() {
                    refresh_parent = step.parent_needs_refresh;
                    self.inline_interactive_state = Some(step.parent);
                }
            }
            KeyCode::Up | KeyCode::BackTab => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Char('k') if modifiers.contains(KeyModifiers::CONTROL) => {
                picker.selected = picker.selected.saturating_sub(1)
            }
            KeyCode::Char('k') | KeyCode::Char('K') => {
                picker.selected = picker.selected.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') | KeyCode::Char('J') => {
                picker.selected = (picker.selected + 1).min(last)
            }
            KeyCode::Home | KeyCode::PageUp => picker.selected = 0,
            KeyCode::End | KeyCode::PageDown => picker.selected = last,
            KeyCode::Enter => {
                let effort = picker
                    .selected_entry()
                    .and_then(|entry| entry.effort.clone());
                let Some(step) = picker.effort_step.take() else {
                    return;
                };
                let crate::tui::ModelEffortStep {
                    model,
                    parent,
                    save_default,
                    parent_needs_refresh,
                } = *step;
                refresh_parent = parent_needs_refresh;
                let parent_index = parent.selected_entry_index();
                // Back to the list first: a failed switch or a saved default
                // leaves the user in the model list, not in the step.
                self.inline_interactive_state = Some(parent);
                if save_default {
                    if let Some(idx) = parent_index {
                        self.save_model_picker_default(idx, &model, effort.as_deref());
                    }
                } else {
                    self.apply_model_picker_choice(model, effort);
                }
            }
            _ => {}
        }
        if refresh_parent {
            self.refresh_open_model_picker_after_catalog_update();
        }
    }
}
