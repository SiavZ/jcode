// Purpose: Reopen the appropriate picker after route or authentication updates.
// Invariants: Preserve draft text and defer replacement when an effort step owns focus.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
use super::*;

impl App {
    pub(super) fn open_model_picker_preserving_input(&mut self) {
        self.open_model_picker_inner(true);
    }

    /// Rebuild an already-open `/model` picker after a fresh catalog arrives.
    ///
    /// Catalog updates only invalidate the picker cache, so a picker opened on
    /// placeholder ("remote-catalog") rows would keep showing them until the
    /// user closed and reopened it. Reopen in place instead, preserving the
    /// typed filter.
    pub(in crate::tui::app) fn refresh_open_model_picker_after_catalog_update(&mut self) {
        if !self.auth_catalog_refresh_pending && self.refresh_open_agent_model_picker() {
            return;
        }
        if let Some(step) = self
            .inline_interactive_state
            .as_mut()
            .and_then(|picker| picker.effort_step.as_mut())
        {
            step.parent_needs_refresh = true;
        }
        let picker_open = self
            .inline_interactive_state
            .as_ref()
            .is_some_and(picker_is_runtime_model_picker);
        if picker_open && !self.auth_catalog_refresh_pending {
            self.open_model_picker_preserving_input();
        }
    }

    /// Whether the remote loop should fetch full catalog routes now: a names-only
    /// update left them stale and the user is looking at `/model`. Fetching only
    /// then keeps the server's oversized-frame protection for idle clients.
    pub(in crate::tui::app) fn take_stale_model_routes_fetch(&mut self) -> bool {
        let picker_open = self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|picker| {
                picker_is_runtime_model_picker(picker)
                    || matches!(
                        agent_models_picker_view(picker),
                        Some(AgentModelsPickerView::Models(_))
                    )
            });
        if !picker_open || !self.remote_model_routes_stale {
            return false;
        }
        self.remote_model_routes_stale = false;
        true
    }

    /// Apply a completed auth-driven catalog refresh to an already-open picker.
    /// Login/import can finish while `/model` is visible, so merely invalidating
    /// its cache would leave the stale pre-login entries on screen until the user
    /// closed and reopened it.
    pub(in crate::tui::app) fn finish_auth_catalog_refresh(&mut self) {
        let was_pending = self.auth_catalog_refresh_pending;
        self.auth_catalog_refresh_pending = false;
        self.invalidate_model_picker_cache();
        if was_pending {
            self.refresh_open_model_picker_after_catalog_update();
        }
    }
}
