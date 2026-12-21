// Purpose: Identify the active agent view and adapt runtime choices for role overrides.
// Invariants: Keep inherit and saved overrides selectable in the requested session or global scope.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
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

            if let Some(saved) = configured.as_deref()
                && !jcode_provider_core::is_model_picker_placeholder(saved)
            {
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
}
