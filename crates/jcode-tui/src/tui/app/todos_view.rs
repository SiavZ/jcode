use super::App;
use crate::side_panel::{
    SidePanelPage, SidePanelPageFormat, SidePanelPageSource, SidePanelSnapshot,
};
use crate::todo::TodoItem;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

pub(super) const TODOS_VIEW_PAGE_ID: &str = "session_todos";
const TODOS_VIEW_TITLE: &str = "Todos";
/// Display-message role used by the inline chat todo card.
const TODO_CARD_ROLE: &str = "todos";

mod panel;
#[path = "todos_remote_cache.rs"]
pub(super) mod remote_cache;
pub(super) use panel::*;
mod payload;
pub(crate) use payload::*;
mod markdown;
use markdown::*;
impl App {
    fn current_todo_state(&self) -> std::sync::Arc<remote_cache::TodoState> {
        // A session-bound remote snapshot can arrive before History. SSH still
        // never reads local todo files, including for the requested resume id.
        let session_id = self
            .active_client_session_id()
            .or(self.resume_session_id.as_deref());
        if crate::tui::is_ssh_remote() || self.remote_todos_payload.is_some() {
            let payload = self
                .remote_todos_payload
                .as_ref()
                .filter(|(id, _)| Some(id.as_str()) == session_id)
                .map(|(_, payload)| payload.as_str());
            return remote_cache::load(&self.remote_todos_cache, payload);
        }
        std::sync::Arc::new((
            load_current_session_todos(session_id),
            load_current_session_plan(session_id),
            load_current_session_goals(session_id),
            Vec::new(),
        ))
    }

    pub(super) fn remote_todos_refresh_due(&mut self) -> bool {
        // Any client that renders from a server snapshot must keep polling it.
        // A local resume seeds `remote_todos_payload` before History, and from
        // then on `current_todo_state` ignores disk. Without polling, the card
        // froze at the resume snapshot while the stored plan kept advancing.
        if !(crate::tui::is_ssh_remote() || self.remote_todos_payload.is_some())
            || !(self.todos_view_enabled
                || self.latest_todo_card_index().is_some()
                || crate::config::config().display.pin_todos)
            || self
                .remote_todos_requested_at
                .is_some_and(|at| at.elapsed() < self.remote_todos_poll_interval())
        {
            return false;
        }
        self.remote_todos_requested_at = Some(Instant::now());
        true
    }

    /// Todos only change while a turn runs (the todo tool) or through an
    /// explicit command, both of which clear `remote_todos_requested_at` for an
    /// immediate refresh. An idle session therefore needs only a slow safety
    /// poll: a 2s poll from every open window kept the shared server and each
    /// client waking for nothing.
    ///
    /// The fast poll during a turn exists to show changes made by something
    /// other than this session's own todo tool, such as a swarm worker. Nobody
    /// sees that in an unfocused window, and gaining focus refreshes at once,
    /// so a background turn polls slowly too.
    fn remote_todos_poll_interval(&self) -> std::time::Duration {
        // A server that pushes every change needs no poll at all. A request
        // is still sent when `remote_todos_requested_at` is cleared (focus,
        // the todo tool, attach), and this long interval only catches a push
        // that was somehow lost.
        if self.remote_todos_pushed {
            return std::time::Duration::from_secs(600);
        }
        if self.is_processing() && self.client_focused {
            std::time::Duration::from_secs(2)
        } else {
            std::time::Duration::from_secs(30)
        }
    }

    /// Ask for a fresh remote todo snapshot on the next tick.
    pub(super) fn request_remote_todos_refresh_soon(&mut self) {
        self.remote_todos_requested_at = None;
    }

    pub(super) fn todos_view_enabled(&self) -> bool {
        self.todos_view_enabled
    }

    pub(super) fn latest_todo_card_index(&self) -> Option<usize> {
        self.display_messages
            .iter()
            .rposition(|message| message.role == TODO_CARD_ROLE)
    }

    /// Show the session todo list as an inline card in the chat transcript, or
    /// dismiss it when the card is already the trailing message.
    pub(super) fn toggle_todo_card(&mut self) {
        if let Some(idx) = self.latest_todo_card_index()
            && idx + 1 == self.display_messages.len()
        {
            self.remove_display_message(idx);
            self.todo_card_rendered_hash = 0;
            self.set_status_notice("Todos card dismissed");
            return;
        }
        self.show_todo_card();
    }

    /// Push (or move to the bottom) the inline todo card with fresh data. The
    /// transcript keeps at most one card so repeated toggles don't stack.
    pub(super) fn show_todo_card(&mut self) {
        let session_id = self.active_client_session_id().map(str::to_string);
        let state = self.current_todo_state();
        let (todos, plan, goals, agents) = &*state;
        let tasks = self.todo_card_background_tasks(todos);
        let content = with_background_tasks(
            todo_card_payload_json_with_agents(todos, plan, goals, agents),
            &tasks,
        );
        self.todo_card_rendered_hash =
            hash_todos_payload(session_id.as_deref(), todos, plan, goals)
                ^ hash_todo_card_agents(agents)
                ^ hash_background_tasks(&tasks);

        if let Some(idx) = self.latest_todo_card_index() {
            if idx + 1 == self.display_messages.len() {
                self.replace_display_message_content(idx, content);
                return;
            }
            self.remove_display_message(idx);
        }
        self.push_display_message(crate::tui::DisplayMessage::todos(content));
        self.set_status_notice("Todos card");
    }

    /// Live-refresh the inline todo card when the session todo list changed.
    /// Returns true when the transcript was updated.
    pub(super) fn refresh_todo_card_if_needed(&mut self) -> bool {
        let Some(idx) = self.latest_todo_card_index() else {
            return false;
        };
        let session_id = self.active_client_session_id().map(str::to_string);
        let state = self.current_todo_state();
        let (todos, plan, goals, agents) = &*state;
        let tasks = self.todo_card_background_tasks(todos);
        let next_hash = hash_todos_payload(session_id.as_deref(), todos, plan, goals)
            ^ hash_todo_card_agents(agents)
            ^ hash_background_tasks(&tasks);
        if next_hash == self.todo_card_rendered_hash {
            return false;
        }
        self.todo_card_rendered_hash = next_hash;
        let content = with_background_tasks(
            todo_card_payload_json_with_agents(todos, plan, goals, agents),
            &tasks,
        );
        self.replace_display_message_content(idx, content)
    }

    /// Live-refresh the payload behind the pinned todo band
    /// (`display.pin_todos`). Returns true when the payload changed and the
    /// viewport should redraw. Disk reads are throttled to once per second.
    pub(super) fn refresh_pinned_todos_if_needed(&mut self) -> bool {
        // Replay state comes exclusively from historical events or explicit
        // snapshots. Today's file must never replace a historical pinned card.
        if self.is_replay {
            return false;
        }
        if !crate::config::config().display.pin_todos {
            if self.pinned_todos_payload.is_some() {
                self.pinned_todos_payload = None;
                self.pinned_todos_rendered_hash = 0;
                return true;
            }
            return false;
        }
        const REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
        if let Some(checked_at) = self.pinned_todos_checked_at
            && checked_at.elapsed() < REFRESH_INTERVAL
        {
            return false;
        }
        self.pinned_todos_checked_at = Some(Instant::now());
        let session_id = self.active_client_session_id().map(str::to_string);
        let state = self.current_todo_state();
        let (todos, plan, goals, hosted) = &*state;
        if todos.is_empty() {
            if self.pinned_todos_payload.is_some() {
                self.pinned_todos_payload = None;
                self.pinned_todos_rendered_hash = 0;
                return true;
            }
            return false;
        }
        let mut agents = self.todo_card_agents(todos);
        agents.retain(|agent| {
            !hosted
                .iter()
                .any(|worker| worker.session_id == agent.session_id)
        });
        agents.extend_from_slice(hosted);
        let tasks = self.todo_card_background_tasks(todos);
        let next_hash = hash_todos_payload(session_id.as_deref(), todos, plan, goals)
            ^ hash_todo_card_agents(&agents)
            ^ hash_background_tasks(&tasks);
        if next_hash == self.pinned_todos_rendered_hash && self.pinned_todos_payload.is_some() {
            return false;
        }
        self.pinned_todos_rendered_hash = next_hash;
        self.pinned_plan_balance_row = crate::todo::throughput::imbalance_row(todos);
        self.pinned_todos_payload = Some(with_background_tasks(
            todo_card_payload_json_with_agents(todos, plan, goals, &agents),
            &tasks,
        ));
        true
    }

    pub(super) fn todo_card_background_tasks(
        &self,
        todos: &[TodoItem],
    ) -> Vec<crate::tui::ui::TodoCardBackgroundTask> {
        let mut tasks = Vec::new();
        for todo in todos {
            if !crate::todo::is_incomplete_todo(todo) {
                continue;
            }
            for id in &todo.waiting_on {
                if tasks
                    .iter()
                    .any(|task: &crate::tui::ui::TodoCardBackgroundTask| &task.task_id == id)
                {
                    continue;
                }
                if self.running_todo_await_dependency(id) {
                    tasks.push(crate::tui::ui::TodoCardBackgroundTask {
                        task_id: id.clone(),
                        label: "Swarm await".into(),
                        percent: None,
                    });
                    continue;
                }
                let Some(status) = self.running_todo_background_dependency(id) else {
                    continue;
                };
                let row = self
                    .background_task_rows_ref()
                    .iter()
                    .find(|row| &row.task_id == id);
                tasks.push(crate::tui::ui::TodoCardBackgroundTask {
                    task_id: id.clone(),
                    label: row
                        .map(|row| row.label.clone())
                        .or(status.display_name)
                        .unwrap_or(status.tool_name),
                    percent: row
                        .and_then(|row| row.percent)
                        .or_else(|| status.progress.and_then(|progress| progress.percent)),
                });
            }
        }
        tasks
    }

    /// Swarm workers referenced by `assigned_to` on any todo, snapshotted from
    /// the live member list the client already receives.
    fn todo_card_agents(&self, todos: &[TodoItem]) -> Vec<crate::tui::ui::TodoCardAgent> {
        if todos.iter().all(|todo| todo.assigned_to.is_none()) {
            return Vec::new();
        }
        self.remote_swarm_members
            .iter()
            .map(|member| {
                let mut agent = crate::tui::ui::TodoCardAgent::from_member(member);
                agent.shortcut = self.swarm_agent_shortcut_digit(&member.session_id);
                if jcode_tui_render::swarm_gallery::is_active_status(&member.status)
                    && let Some(received_at) = self.remote_swarm_members_received_at
                {
                    advance_todo_agent_elapsed(&mut agent, received_at.elapsed());
                }
                agent
            })
            .filter(|agent| {
                todos.iter().any(|todo| {
                    todo.assigned_to.as_deref().is_some_and(|assigned| {
                        assigned == agent.session_id || agent.name.as_deref() == Some(assigned)
                    })
                })
            })
            .collect()
    }

    /// The pinned-band renderer that reads this is landing separately, so the
    /// accessor is allowed to be unused (outside tests) until it does.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn pinned_todos_payload_ref(&self) -> Option<&str> {
        self.pinned_todos_payload.as_deref()
    }

    /// Force the pinned todo band to re-read state on the next tick, bypassing
    /// the 1s throttle. Used right after the user toggles `/todos pin`.
    pub(super) fn refresh_pinned_todos_now(&mut self) {
        self.pinned_todos_checked_at = None;
        self.refresh_pinned_todos_if_needed();
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "todos_view_tests.rs"]
mod tests;
