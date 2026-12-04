//! Purpose: keep agent-role model choices bound to the server catalog and scope.
use super::helpers::{
    agent_model_default_summary, agent_model_target_config_path, agent_model_target_slug,
    load_agent_model_override, model_entry_base_name, model_entry_saved_spec,
};
use super::*;
use crate::tui::AgentModelTarget;
/// Which `/agents` view is open, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentModelsPickerView {
    /// The role list (swarm, review, judge, memory, ambient).
    Targets,
    /// The model list for one role.
    Models(crate::tui::AgentModelTarget),
}

pub(crate) fn agent_models_picker_view(
    picker: &InlineInteractiveState,
) -> Option<AgentModelsPickerView> {
    if picker.kind != PickerKind::Model || picker.effort_step.is_some() {
        return None;
    }
    if picker.is_agent_target_picker() {
        return Some(AgentModelsPickerView::Targets);
    }
    picker.entries.iter().find_map(|entry| match entry.action {
        PickerAction::AgentModelChoice { target, .. } => {
            Some(AgentModelsPickerView::Models(target))
        }
        _ => None,
    })
}

impl App {
    pub(crate) fn open_agent_model_picker(&mut self, target: AgentModelTarget) {
        if !self.is_remote
            && crate::tui::app::commands_dispatch::ssh_local_action_blocked(
                self,
                "Agent model configuration",
            )
        {
            return;
        }
        self.open_model_picker();
        if !crate::tui::is_ssh_remote() {
            let load_started = std::time::Instant::now();
            while self.pending_model_picker_load.is_some()
                && load_started.elapsed() < std::time::Duration::from_secs(2)
            {
                if self.poll_model_picker_load() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        self.configure_agent_model_picker(target);
    }

    pub(super) fn configure_agent_model_picker(&mut self, target: AgentModelTarget) {
        let global_scope = self.agent_models_global_scope;
        let configured = if crate::tui::is_ssh_remote() {
            if global_scope {
                None
            } else {
                self.session
                    .agent_model_overrides
                    .get(agent_model_target_slug(target))
                    .cloned()
            }
        } else if global_scope {
            load_agent_model_override(target)
        } else {
            self.session
                .effective_agent_model(agent_model_target_slug(target), None)
        };
        let inherit_summary = agent_model_default_summary(target, self);
        let previous = self.inline_interactive_state.as_ref().and_then(|picker| {
            picker
                .selected_entry()
                .filter(|entry| matches!(entry.action, PickerAction::AgentModelChoice { .. }))
                .map(|entry| (entry.name.clone(), picker.column))
        });
        if let Some(ref mut picker) = self.inline_interactive_state {
            if target == AgentModelTarget::Memory {
                picker.entries.retain(|entry| {
                    matches!(
                        crate::provider::provider_for_model(&model_entry_base_name(entry)),
                        Some("openai" | "claude")
                    )
                });
            }

            for entry in &mut picker.entries {
                for option in &mut entry.options {
                    if option.api_method == "current" {
                        option.available = false;
                        option.provider = "server catalog pending".into();
                    }
                }
                let matches_saved = configured.as_deref().map(|saved| {
                    let base = model_entry_base_name(entry);
                    model_entry_saved_spec(entry) == saved || base == saved
                }) == Some(true);
                entry.action = PickerAction::AgentModelChoice {
                    target,
                    clear_override: false,
                };
                entry.is_current = matches_saved;
                entry.is_default = false;
            }

            if let Some(saved) = configured.as_deref() {
                let already_present = picker.entries.iter().any(|entry| {
                    model_entry_saved_spec(entry) == saved || model_entry_base_name(entry) == saved
                });
                if !already_present {
                    picker.entries.insert(
                        0,
                        PickerEntry {
                            name: saved.to_string(),
                            options: vec![PickerOption {
                                provider: "saved override".to_string(),
                                api_method: agent_model_target_config_path(target).to_string(),
                                available: true,
                                detail: "not in current picker catalog".to_string(),
                                estimated_reference_cost_micros: None,
                            }],
                            action: PickerAction::AgentModelChoice {
                                target,
                                clear_override: false,
                            },
                            selected_option: 0,
                            is_current: true,
                            is_default: false,
                            is_favorite: false,
                            recommended: false,
                            recommendation_rank: usize::MAX,
                            usage_score: 0,
                            old: false,
                            created_date: None,
                            effort: None,
                        },
                    );
                }
            }

            picker.entries.insert(
                0,
                PickerEntry {
                    name: if global_scope {
                        format!("use global fallback ({})", inherit_summary)
                    } else {
                        "use global default [session]".to_string()
                    },
                    options: vec![PickerOption {
                        provider: "default".to_string(),
                        api_method: agent_model_target_config_path(target).to_string(),
                        available: true,
                        detail: if global_scope {
                            "clear global default".to_string()
                        } else {
                            format!("clear only this session override · {}", inherit_summary)
                        },
                        estimated_reference_cost_micros: None,
                    }],
                    action: PickerAction::AgentModelChoice {
                        target,
                        clear_override: true,
                    },
                    selected_option: 0,
                    is_current: configured.is_none()
                        && !(crate::tui::is_ssh_remote() && global_scope),
                    is_default: false,
                    is_favorite: false,
                    recommended: false,
                    recommendation_rank: usize::MAX,
                    usage_score: 0,
                    old: false,
                    created_date: None,
                    effort: None,
                },
            );

            let mut inherit = picker.entries[0].clone();
            inherit.name = "inherit coordinator".to_string();
            inherit.options[0].provider = "inherit".to_string();
            inherit.options[0].detail = if global_scope {
                "global default: inherit coordinator"
            } else {
                "session: bypass global default"
            }
            .to_string();
            inherit.action = PickerAction::AgentModelChoice {
                target,
                clear_override: false,
            };
            inherit.is_current = configured.as_deref() == Some("inherit");
            picker.entries.insert(1, inherit);
            for entry in &mut picker.entries {
                for option in &mut entry.options {
                    option.detail = format!(
                        "[{}] {}",
                        if global_scope { "global" } else { "session" },
                        option.detail
                    );
                }
            }

            if target == AgentModelTarget::Memory {
                for entry in &mut picker.entries {
                    for option in &mut entry.options {
                        option.detail =
                            format!("Extraction only; recall uses Jev. {}", option.detail);
                    }
                }
            }

            picker.filtered = (0..picker.entries.len()).collect();
            picker.selected = picker
                .entries
                .iter()
                .position(|entry| entry.is_current)
                .unwrap_or(0);
            picker.column = 0;
            Self::apply_inline_interactive_filter(picker);
            if let Some((name, column)) = previous {
                if let Some(selected) = picker
                    .filtered
                    .iter()
                    .position(|&index| picker.entries[index].name == name)
                {
                    picker.selected = selected;
                }
                picker.column = column.min(picker.max_navigable_column());
            }
        }
    }

    pub(super) fn refresh_open_agent_model_picker(&mut self) -> bool {
        let Some(picker) = self.inline_interactive_state.as_ref() else {
            return false;
        };
        let Some(view) = super::agent_models_picker_view(picker) else {
            return false;
        };
        let filter = picker.filter.clone();
        let selected = picker.selected_entry().map(|entry| entry.name.clone());
        let column = picker.column;
        match view {
            super::AgentModelsPickerView::Targets => self.open_agents_picker(),
            super::AgentModelsPickerView::Models(target) => self.open_agent_model_picker(target),
        }
        if let Some(picker) = self.inline_interactive_state.as_mut() {
            picker.filter = filter;
            Self::apply_inline_interactive_filter(picker);
            if let Some(name) = selected
                && let Some(index) = picker
                    .filtered
                    .iter()
                    .position(|&index| picker.entries[index].name == name)
            {
                picker.selected = index;
            }
            picker.column = column.min(picker.max_navigable_column());
        }
        true
    }
    pub(in crate::tui::app) fn apply_history_agent_settings(
        &mut self,
        authoritative: bool,
        subagent_model: Option<String>,
        overrides: crate::session::AgentModelOverrides,
        autoreview: Option<bool>,
        autojudge: Option<bool>,
    ) {
        if authoritative || subagent_model.is_some() {
            self.session.subagent_model = subagent_model;
        }
        if authoritative || !overrides.is_empty() {
            self.session.agent_model_overrides = overrides;
        }
        if authoritative || autoreview.is_some() {
            self.session.autoreview_enabled = autoreview;
            self.autoreview_enabled = autoreview.unwrap_or_else(|| {
                if crate::tui::is_ssh_remote() {
                    false
                } else {
                    crate::config::config().autoreview.enabled
                }
            });
        }
        if authoritative || autojudge.is_some() {
            self.session.autojudge_enabled = autojudge;
            self.autojudge_enabled = autojudge.unwrap_or_else(|| {
                if crate::tui::is_ssh_remote() {
                    false
                } else {
                    crate::config::config().autojudge.enabled
                }
            });
        }
    }
}
