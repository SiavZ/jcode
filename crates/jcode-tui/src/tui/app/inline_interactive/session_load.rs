// Purpose: Load resume, active-session and catch-up overlays and refresh their presence data.
// Invariants: Preserve the current session and picker mode as intermediate and final lists arrive.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn open_session_picker(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Local session picker") {
            return;
        }
        let current_dir = self.session.working_dir.clone();
        // Even the cached list can contain tens of MB of search text. Never
        // deserialize it on the input thread before showing the overlay.
        let mut picker = SessionPicker::loading();
        picker.set_current_dir(current_dir);
        picker.set_current_session_id(Some(super::super::commands::active_session_id(self)));
        // `/resume` opens search-first: typing filters immediately.
        picker.apply_resume_project_scope_default();
        picker.focus_search_input();
        self.session_picker_overlay = Some(RefCell::new(picker));
        self.session_picker_mode = SessionPickerMode::Resume;
        self.set_status_notice("Loading sessions...");
        self.start_session_picker_load();
    }

    /// Open the active sessions manager: the session picker scoped to live
    /// (open) sessions, showing which are still working on a response and
    /// which are ready for input. Reached via Left arrow on an empty input
    /// (when `display.active_sessions_manager` is enabled) or `/active`.
    pub(in crate::tui::app) fn open_active_sessions_picker(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(
            self,
            "Local active-session picker",
        ) {
            return;
        }
        let current_dir = self.session.working_dir.clone();
        let mut picker = SessionPicker::loading();
        picker.set_current_dir(current_dir);
        picker.set_current_session_id(Some(super::super::commands::active_session_id(self)));
        picker.activate_active_filter();
        self.session_picker_overlay = Some(RefCell::new(picker));
        self.session_picker_mode = SessionPickerMode::ActiveSessions;
        self.set_status_notice("Loading active sessions...");
        self.start_session_picker_load();
    }

    /// Opt-in Left-arrow gesture: pressing Left on an empty input opens the
    /// active sessions manager. Gated behind `display.active_sessions_manager`
    /// so the default input behavior is unchanged. Returns true when the
    /// gesture fired.
    pub(in crate::tui::app) fn maybe_open_active_sessions_on_left(&mut self) -> bool {
        if !self.input.is_empty() || self.cursor_pos != 0 {
            return false;
        }
        if !crate::config::config().display.active_sessions_manager {
            return false;
        }
        self.open_active_sessions_picker();
        true
    }

    /// Tick hook: while the session picker overlay is up, periodically refresh
    /// the live presence snapshot so working/ready badges (and the Active view
    /// membership) track reality. Returns true when a redraw is needed.
    pub(in crate::tui::app) fn poll_session_picker_presence(&mut self) -> bool {
        let Some(picker_cell) = self.session_picker_overlay.as_ref() else {
            return false;
        };
        picker_cell.borrow_mut().maybe_refresh_live_presence()
    }

    fn start_session_picker_load(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending_session_picker_load =
            Some(super::super::PendingSessionPickerLoad { receiver: rx });

        tokio::task::spawn_blocking(move || {
            session_picker::send_session_list_updates(tx);
        });
    }

    /// Rebuild the picker overlay from a freshly loaded session list, applying
    /// the filter for the active picker mode. Returns true when the overlay was
    /// (re)built so the caller can request a redraw.
    fn apply_loaded_session_picker(
        &mut self,
        server_groups: Vec<session_picker::ServerGroup>,
        orphan_sessions: Vec<session_picker::SessionInfo>,
    ) -> bool {
        // When a picker overlay is already on screen (the common case: the cached
        // list rendered instantly and this is the async full-refresh landing),
        // reseed it in place so the user's selection, scroll, search, focus, and
        // multi-select survive the swap. Rebuilding a fresh picker here used to
        // yank the view out from under the user a second or two after they opened
        // `/resume`, which felt like a lag/jump.
        let has_overlay = self.session_picker_overlay.is_some();
        if has_overlay {
            let notice = match self.session_picker_mode {
                SessionPickerMode::Resume => {
                    if let Some(existing) = self.session_picker_overlay.as_ref() {
                        let mut picker = existing.borrow_mut();
                        picker.reseed_resume_grouped(server_groups, orphan_sessions);
                    }
                    "Sessions loaded"
                }
                SessionPickerMode::CatchUp => {
                    if let Some(existing) = self.session_picker_overlay.as_ref() {
                        let mut picker = existing.borrow_mut();
                        // Keep the catch-up filter active; reseed preserves it.
                        picker.activate_catchup_filter();
                        picker.reseed_grouped(server_groups, orphan_sessions);
                    }
                    "Catch Up sessions loaded"
                }
                SessionPickerMode::ActiveSessions => {
                    if let Some(existing) = self.session_picker_overlay.as_ref() {
                        let mut picker = existing.borrow_mut();
                        // Keep the active filter; reseed preserves it and
                        // refreshes the live presence snapshot.
                        picker.activate_active_filter();
                        picker.reseed_grouped(server_groups, orphan_sessions);
                    }
                    "Active sessions loaded"
                }
                SessionPickerMode::Onboarding => return false,
            };
            self.set_status_notice(notice);
            return true;
        }

        match self.session_picker_mode {
            SessionPickerMode::Resume => {
                let mut picker = SessionPicker::new_grouped(server_groups, orphan_sessions);
                picker.set_current_dir(self.session.working_dir.clone());
                picker
                    .set_current_session_id(Some(super::super::commands::active_session_id(self)));
                picker.apply_resume_project_scope_default();
                picker.focus_search_input();
                self.session_picker_overlay = Some(RefCell::new(picker));
                self.set_status_notice("Sessions loaded");
                true
            }
            SessionPickerMode::CatchUp => {
                let mut picker = SessionPicker::new_grouped(server_groups, orphan_sessions);
                picker.activate_catchup_filter();
                picker.set_current_dir(self.session.working_dir.clone());
                self.session_picker_overlay = Some(RefCell::new(picker));
                self.set_status_notice("Catch Up sessions loaded");
                true
            }
            SessionPickerMode::ActiveSessions => {
                let mut picker = SessionPicker::new_grouped(server_groups, orphan_sessions);
                picker.set_current_dir(self.session.working_dir.clone());
                picker
                    .set_current_session_id(Some(super::super::commands::active_session_id(self)));
                picker.activate_active_filter();
                self.session_picker_overlay = Some(RefCell::new(picker));
                self.set_status_notice("Active sessions loaded");
                true
            }
            // Onboarding constructs its action-only picker synchronously, so it
            // never flows through this async path.
            SessionPickerMode::Onboarding => false,
        }
    }

    pub(in crate::tui::app) fn poll_session_picker_load(&mut self) -> bool {
        let recv_result = {
            let Some(pending) = self.pending_session_picker_load.as_ref() else {
                return false;
            };
            pending.receiver.try_recv()
        };

        let picker_active = self.session_picker_overlay.is_some()
            && matches!(
                self.session_picker_mode,
                SessionPickerMode::Resume
                    | SessionPickerMode::CatchUp
                    | SessionPickerMode::ActiveSessions
            );

        match recv_result {
            Ok(session_picker::SessionListUpdate::CloudUnavailable(warning)) => {
                if picker_active && let Some(picker) = self.session_picker_overlay.as_ref() {
                    picker.borrow_mut().set_cloud_warning(warning);
                    return true;
                }
                false
            }
            Ok(session_picker::SessionListUpdate::Cached((server_groups, orphan_sessions))) => {
                if picker_active {
                    let changed = self.apply_loaded_session_picker(server_groups, orphan_sessions);
                    self.set_status_notice("Refreshing sessions...");
                    return changed;
                }
                false
            }
            Ok(session_picker::SessionListUpdate::Fresh(Ok((server_groups, orphan_sessions)))) => {
                self.pending_session_picker_load = None;
                if picker_active {
                    return self.apply_loaded_session_picker(server_groups, orphan_sessions);
                }
                false
            }
            Ok(session_picker::SessionListUpdate::Fresh(Err(e))) => {
                self.pending_session_picker_load = None;
                if picker_active {
                    self.session_picker_overlay = None;
                    self.push_display_message(DisplayMessage::error(format!(
                        "Failed to load sessions: {}",
                        e
                    )));
                    self.set_status_notice("Session load failed");
                    return true;
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending_session_picker_load = None;
                if picker_active {
                    self.session_picker_overlay = None;
                    self.push_display_message(DisplayMessage::error(
                        "Session loading stopped before returning a result.".to_string(),
                    ));
                    self.set_status_notice("Session load failed");
                    return true;
                }
                false
            }
        }
    }

    pub(in crate::tui::app) fn open_catchup_picker(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Local catch-up picker")
        {
            return;
        }
        let current_session_id = super::super::commands::active_session_id(self);
        if catchup_candidates(&current_session_id).is_empty() {
            self.push_display_message(DisplayMessage::system(
                "No sessions currently need catch up.".to_string(),
            ));
            self.set_status_notice("Catch Up: none waiting");
            return;
        }

        // Both cached and fresh lists arrive off-thread, just like /resume.
        let mut picker = SessionPicker::loading();
        // Ensure the filter is applied even on the loading placeholder so the
        // refreshed list lands in the catch-up view.
        picker.activate_catchup_filter();
        self.session_picker_overlay = Some(RefCell::new(picker));
        self.session_picker_mode = SessionPickerMode::CatchUp;
        self.set_status_notice("Loading Catch Up sessions...");
        self.start_session_picker_load();
    }
}
