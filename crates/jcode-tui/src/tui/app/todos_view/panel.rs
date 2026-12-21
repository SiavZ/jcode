// Purpose: Keep the transient Todos side panel page in sync with remote and local todo state and handle the /todos card, panel, pin and status subcommands.
// Invariants: Remote todos for another session or an unchanged payload are ignored without repaint, and the Todos page is never persisted to side panel storage.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// └── crates/jcode-tui/src/tui/keybind/toggles.rs
use super::*;

impl App {
    /// Store a server todo snapshot. Returns true when it differs from the one
    /// already held, which is the only case that needs a repaint.
    ///
    /// The safety poll answers with the same snapshot nearly every time.
    /// Treating each answer as a change cost a full frame per poll in every
    /// open window: measured 2.4 such frames a second across the clients of
    /// one machine, all repainting an unchanged todo list.
    pub(in crate::tui::app) fn receive_remote_todos(
        &mut self,
        session_id: String,
        payload: String,
    ) -> bool {
        let expected = self
            .active_client_session_id()
            .or(self.resume_session_id.as_deref());
        if expected != Some(session_id.as_str()) {
            return false;
        }
        if self
            .remote_todos_payload
            .as_ref()
            .is_some_and(|(held_session, held)| *held_session == session_id && *held == payload)
        {
            return false;
        }
        self.remote_todos_payload = Some((session_id.clone(), payload));
        let state = self.current_todo_state();
        self.live_todo_worker_session = state
            .3
            .iter()
            .any(|worker| {
                worker.status == "running"
                    && state.0.iter().any(|todo| {
                        matches!(todo.status.as_str(), "in_progress" | "pending")
                            && todo.blocked_by.is_empty()
                            && !crate::todo::todo_requires_user_auth(todo)
                            && todo.assigned_to.as_deref() == Some(worker.session_id.as_str())
                    })
            })
            .then_some(session_id);
        self.refresh_todo_card_if_needed();
        self.refresh_todos_view_now();
        self.refresh_pinned_todos_now();
        true
    }

    /// Keep the last plan visible offline, but do not animate obsolete telemetry.
    pub(in crate::tui::app) fn disconnect_todo_workers(&mut self) {
        self.remote_todos_pushed = false;
        self.request_remote_todos_refresh_soon();
        if let Some((id, raw)) = &self.remote_todos_payload
            && let Ok(serde_json::Value::Object(mut card)) = serde_json::from_str(raw)
            && card.remove("workers").is_some()
        {
            card.remove("worker_live");
            self.receive_remote_todos(id.clone(), serde_json::Value::Object(card).to_string());
        }
    }

    pub(in crate::tui::app) fn set_todos_view_enabled(&mut self, enabled: bool, focus: bool) {
        if enabled && focus {
            self.side_panel_user_hidden = false;
            self.side_panel_explicit_hidden = false;
        }
        self.todos_view_enabled = enabled;
        if enabled {
            self.refresh_todos_view_cache(true);
        } else {
            self.clear_todos_view_cache();
        }

        let mut snapshot = self.snapshot_without_todos_view();
        if enabled {
            snapshot = self.decorate_side_panel_with_todos_view(snapshot, focus);
        } else if snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = self
                .last_side_panel_focus_id
                .clone()
                .filter(|id| snapshot.pages.iter().any(|page| page.id == *id))
                .or_else(|| snapshot.pages.first().map(|page| page.id.clone()));
        }
        self.apply_side_panel_snapshot(snapshot);
    }

    pub(in crate::tui::app) fn decorate_side_panel_with_todos_view(
        &self,
        mut snapshot: SidePanelSnapshot,
        focus_todos: bool,
    ) -> SidePanelSnapshot {
        if !self.todos_view_enabled {
            return snapshot;
        }

        snapshot.pages.retain(|page| page.id != TODOS_VIEW_PAGE_ID);
        snapshot.pages.push(self.todos_view_page());
        snapshot.pages.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if focus_todos || snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = Some(TODOS_VIEW_PAGE_ID.to_string());
        }
        snapshot
    }

    pub(in crate::tui::app) fn snapshot_without_todos_view(&self) -> SidePanelSnapshot {
        let mut snapshot = self.side_panel.clone();
        snapshot.pages.retain(|page| page.id != TODOS_VIEW_PAGE_ID);
        if snapshot.focused_page_id.as_deref() == Some(TODOS_VIEW_PAGE_ID) {
            snapshot.focused_page_id = None;
        }
        snapshot
    }

    pub(in crate::tui::app) fn refresh_todos_view_if_needed(&mut self) -> bool {
        if !self.todos_view_enabled {
            return false;
        }
        let changed = self.refresh_todos_view_cache(false);
        if !changed {
            return false;
        }
        self.refresh_todos_view_page();
        true
    }

    pub(in crate::tui::app) fn refresh_todos_view_now(&mut self) -> bool {
        if !self.todos_view_enabled {
            return false;
        }
        let changed = self.refresh_todos_view_cache(true);
        self.refresh_todos_view_page();
        changed
    }

    fn clear_todos_view_cache(&mut self) {
        self.todos_view_markdown.clear();
        self.todos_view_markdown.shrink_to_fit();
        self.todos_view_updated_at_ms = now_ms();
        self.todos_view_rendered_hash = 0;
    }

    fn refresh_todos_view_page(&mut self) {
        if !self.todos_view_enabled {
            return;
        }

        let focus_todos = self.side_panel.focused_page_id.as_deref() == Some(TODOS_VIEW_PAGE_ID);
        let snapshot = self
            .decorate_side_panel_with_todos_view(self.snapshot_without_todos_view(), focus_todos);
        self.apply_side_panel_snapshot(snapshot);
    }

    fn refresh_todos_view_cache(&mut self, force: bool) -> bool {
        let session_id = self.active_client_session_id();
        let state = self.current_todo_state();
        let (todos, plan, goals, _) = &*state;
        let next_hash = hash_todos_payload(session_id, todos, plan, goals);
        if !force && self.todos_view_rendered_hash == next_hash {
            return false;
        }

        self.todos_view_markdown = build_todos_view_markdown(session_id, todos, plan, goals);
        self.todos_view_updated_at_ms = now_ms();
        self.todos_view_rendered_hash = next_hash;
        true
    }

    fn todos_view_page(&self) -> SidePanelPage {
        SidePanelPage {
            id: TODOS_VIEW_PAGE_ID.to_string(),
            title: TODOS_VIEW_TITLE.to_string(),
            file_path: "todos://current-session".to_string(),
            format: SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: SidePanelPageSource::Ephemeral,
            content: if self.todos_view_markdown.trim().is_empty() {
                todos_view_placeholder_markdown()
            } else {
                self.todos_view_markdown.clone()
            },
            updated_at_ms: self.todos_view_updated_at_ms.max(1),
        }
    }
}

pub(in crate::tui::app) fn todos_view_status_message(app: &App) -> String {
    format!(
        "Todo card: shown inline in the chat with /todos or {}.\n\nTodo side-panel screen: {}\n\nPinned todo band: {}\n\nWhen the panel screen is enabled (/todos panel), the side panel shows a transient Todos page dedicated to the current session's todo list and refreshes as the list changes. It is not persisted to session side-panel storage.\n\nWhen the pinned band is enabled (/todos pin), the full todo list stays pinned to the top of the chat transcript while it scrolls, like the previous-prompt preview.",
        crate::tui::keybind::todo_card_key_label(),
        if app.todos_view_enabled() {
            "enabled"
        } else {
            "disabled"
        },
        if crate::config::config().display.pin_todos {
            "enabled"
        } else {
            "disabled"
        }
    )
}

pub(in crate::tui::app) fn handle_todos_view_command(app: &mut App, trimmed: &str) -> bool {
    let arg = if matches!(trimmed, "/todo" | "/todos") {
        ""
    } else if let Some(rest) = trimmed.strip_prefix("/todos ") {
        rest.trim()
    } else {
        return false;
    };

    match arg {
        // Default: show the todo list as an inline chat card (toggles off when
        // the card is already the latest message).
        "" | "card" => {
            app.toggle_todo_card();
        }
        // Legacy side-panel screen, now behind an explicit subcommand.
        "panel" => {
            let enabled = !app.todos_view_enabled();
            app.set_todos_view_enabled(enabled, true);
            if enabled {
                app.set_status_notice("Todos panel: ON");
                app.push_display_message(crate::tui::DisplayMessage::system(
                    "Todo screen enabled. The side panel now shows only this session's todo list."
                        .to_string(),
                ));
            } else {
                app.set_status_notice("Todos panel: OFF");
                app.push_display_message(crate::tui::DisplayMessage::system(
                    "Todo screen disabled.".to_string(),
                ));
            }
        }
        "on" | "panel on" => {
            app.set_todos_view_enabled(true, true);
            app.set_status_notice("Todos panel: ON");
            app.push_display_message(crate::tui::DisplayMessage::system(
                "Todo screen enabled. The side panel now shows only this session's todo list."
                    .to_string(),
            ));
        }
        "off" | "panel off" => {
            app.set_todos_view_enabled(false, false);
            app.set_status_notice("Todos panel: OFF");
            app.push_display_message(crate::tui::DisplayMessage::system(
                "Todo screen disabled.".to_string(),
            ));
        }
        // Pin the full todo list to the top of the chat transcript.
        "pin" | "pin on" | "pin off" => {
            let enabled = match arg {
                "pin on" => true,
                "pin off" => false,
                _ => !crate::config::config().display.pin_todos,
            };
            app.set_status_notice(if enabled {
                "Pinned todos: ON"
            } else {
                "Pinned todos: OFF"
            });
            match crate::config::Config::set_pin_todos(enabled) {
                Ok(()) => app.push_display_message(crate::tui::DisplayMessage::system(
                    if enabled {
                        "Pinned todo band enabled. The todo list stays pinned to the top of the transcript while it scrolls."
                    } else {
                        "Pinned todo band disabled."
                    }
                    .to_string(),
                )),
                Err(error) => app.push_display_message(crate::tui::DisplayMessage::error(
                    format!("Failed to save display.pin_todos: {}", error),
                )),
            }
            app.refresh_pinned_todos_now();
        }
        "status" => {
            app.push_display_message(crate::tui::DisplayMessage::system(
                todos_view_status_message(app),
            ));
        }
        _ => {
            app.push_display_message(crate::tui::DisplayMessage::error(
                "Usage: /todos [card|panel|pin|on|off|status]".to_string(),
            ));
        }
    }

    true
}
