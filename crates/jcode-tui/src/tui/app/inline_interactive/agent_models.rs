// Purpose: Open or refresh role model choices and apply agent settings received with history.
// Invariants: Restore filters and clamp columns on refresh, respecting authoritative empty settings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
//! Keep agent-role model choices bound to the server catalog and scope.
use super::*;
use crate::tui::AgentModelTarget;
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
