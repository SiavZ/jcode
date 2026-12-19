// Purpose: Save canonical worker todos and mirror edits between linked coordinator and worker lanes.
// Invariants: Persist both lane links and mirror through non-recursive writes while retaining worker wait state and guarding stale links.
// Outbound module/file tree:
// crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/todo.rs
// ├── crates/jcode-app-core/src/agent/interrupts/delivery.rs
// ├── crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/mobile_push/payload.rs
// ├── crates/jcode-app-core/src/overnight/supervisor.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/assign_next.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/messaging.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/todo/assessment.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/histories.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/parsing.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/plan_writes.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/schema.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke/todos.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve/prompts.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/ssh_loop_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote_stall_guard_tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/checkpoint_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/improvement_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/interrupted_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/completion_gates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/ownership_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/remote_prompt_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_turn_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_snapshots.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/payload.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
//! Todo persistence plus a re-export of the shared pure policy in
//! `jcode-todo-policy`, so existing `crate::todo::*` callers are unchanged.

use crate::storage;
use anyhow::Result;
use jcode_todo_policy::store::TodoFile;

pub use jcode_todo_policy::*;

mod persistence;
mod snapshot;
pub use persistence::*;
pub use snapshot::*;

#[cfg(test)]
#[path = "todo_native_tests.rs"]
mod native_tests;

/// Save a session's todos and mirror the change across any swarm lane links.
pub fn save_todos(session_id: &str, todos: &[TodoItem]) -> Result<()> {
    let todos = jcode_todo_policy::store::canonicalize_worker_todos(
        &storage::jcode_dir()?,
        session_id,
        todos,
    );
    write_todos(session_id, &todos)?;
    sync_lanes_after_save(session_id, &todos);
    Ok(())
}

// ---------------------------------------------------------------------------
// Swarm lane sync
//
// A launched lane is owned by one worker. The worker's own todo list *is* the
// lane: it is seeded from the coordinator's lane todos, and every save on
// either side mirrors into the other (last save wins). Links are stored on
// both sessions so either save can find its counterpart without the swarm
// server's in-memory state.
// ---------------------------------------------------------------------------

fn load_lane_links(session_id: &str) -> Vec<stages::LaneLink> {
    let path = match todo_state_path(session_id, TodoFile::LaneLinks) {
        Ok(path) => path,
        Err(error) => {
            crate::logging::warn(&format!("Cannot locate todo lane links: {error}"));
            return Vec::new();
        }
    };
    match storage::read_json(&path) {
        Ok(links) => links,
        Err(error) => {
            if path.exists() {
                crate::logging::warn(&format!(
                    "Cannot read todo lane links {}: {error}",
                    path.display()
                ));
            }
            Vec::new()
        }
    }
}

fn save_lane_links(session_id: &str, links: &[stages::LaneLink]) -> Result<()> {
    storage::write_json_fast(&todo_state_path(session_id, TodoFile::LaneLinks)?, links)
}

/// Give `worker` ownership of `lane` from `coordinator`'s todo list: seed the
/// worker's todos with the lane and record the link on both sides. Returns the
/// seeded todos (empty when the lane no longer exists).
pub fn link_worker_lane(coordinator: &str, worker: &str, lane: &str) -> Result<Vec<TodoItem>> {
    let seeded = stages::lane_todos_for_worker(&load_todos(coordinator)?, lane);
    if seeded.is_empty() {
        return Ok(seeded);
    }
    let link = stages::LaneLink {
        coordinator: coordinator.to_string(),
        worker: worker.to_string(),
        lane: lane.to_string(),
    };
    for session in [coordinator, worker] {
        let mut links = load_lane_links(session);
        links.retain(|existing| {
            !(existing.lane == link.lane && existing.coordinator == link.coordinator)
                && !(session == worker && existing.worker == worker)
        });
        links.push(link.clone());
        save_lane_links(session, &links)?;
    }
    write_todos(worker, &seeded)?;
    Ok(seeded)
}

pub fn is_lane_worker(session_id: &str) -> bool {
    load_lane_links(session_id)
        .iter()
        .any(|link| link.worker == session_id)
}

/// Publish native rewrites like a todo-tool save so every client follows.
fn update_native_todos(
    session_id: &str,
    update: impl FnOnce(&[TodoItem]) -> Option<Vec<TodoItem>>,
) -> Result<()> {
    if let Some(todos) = update(&load_todos(session_id)?) {
        save_todos(session_id, &todos)?;
        publish_todos(session_id, load_todos(session_id)?);
    }
    Ok(())
}

/// Mirror a backend's full-list TodoWrite into the session's shared todo views.
pub fn mirror_native_todo_write(session_id: &str, input: &serde_json::Value) -> Result<()> {
    update_native_todos(session_id, |todos| {
        stages::merge_native_todo_write(todos, input)
    })
}

/// At a lane worker's turn end on a backend without jcode's `todo` tool,
/// complete the seeded lane tasks it cannot see, so the lane closes when the
/// worker's work does and neither side is poked about them.
pub fn complete_unmirrored_worker_lane(session_id: &str) -> Result<()> {
    if !is_lane_worker(session_id) {
        return Ok(());
    }
    update_native_todos(session_id, |todos| {
        let mut todos = todos.to_vec();
        stages::complete_unmirrored(&mut todos).then_some(todos)
    })
}

/// Mirror a just-saved todo list across its lane links. A worker's save
/// rewrites its lane in the coordinator's list; a coordinator's save reseeds
/// each linked worker whose lane changed. Writes go through [`write_todos`],
/// so mirroring never echoes back.
fn sync_lanes_after_save(session_id: &str, todos: &[TodoItem]) {
    for link in load_lane_links(session_id) {
        let result = if link.worker == session_id {
            load_todos(&link.coordinator).and_then(|coordinator_todos| {
                match stages::merge_worker_lane(&coordinator_todos, &link, todos) {
                    Some(merged) => {
                        write_todos(&link.coordinator, &merged)?;
                        publish_todos(&link.coordinator, merged);
                        Ok(())
                    }
                    None => Ok(()),
                }
            })
        } else if link.coordinator == session_id {
            let mut lane = stages::lane_todos_for_worker(todos, &link.lane);
            load_todos(&link.worker).and_then(|current| {
                for todo in &mut lane {
                    (todo.waiting_on, todo.waiting_reason) = current
                        .iter()
                        .find(|old| old.id == todo.id)
                        .map(|old| (old.waiting_on.clone(), old.waiting_reason.clone()))
                        .unwrap_or_default();
                }
                // A stale link must never clear a worker that has moved to another lane.
                if current == lane
                    || (lane.is_empty()
                        && current
                            .iter()
                            .any(|item| stages::lane_id(item) != link.lane))
                {
                    return Ok(());
                }
                write_todos(&link.worker, &lane)?;
                let summary = lane_change_summary(&current, &lane);
                publish_todos(&link.worker, lane);
                crate::bus::Bus::global().publish(crate::bus::BusEvent::LaneEdited(
                    crate::bus::LaneEdited {
                        coordinator: link.coordinator.clone(),
                        worker: link.worker.clone(),
                        lane: link.lane.clone(),
                        summary,
                    },
                ));
                Ok(())
            })
        } else {
            Ok(())
        };
        if let Err(error) = result {
            crate::logging::warn(&format!(
                "lane sync {} -> {}: {error}",
                session_id, link.lane
            ));
        }
    }
}

/// Let live views (swarm strip, pinned todos, plan resync) see a mirrored
/// rewrite exactly like a direct todo-tool save.
fn publish_todos(session_id: &str, todos: Vec<TodoItem>) {
    crate::bus::Bus::global().publish(crate::bus::BusEvent::TodoUpdated(crate::bus::TodoEvent {
        session_id: session_id.to_string(),
        todos,
    }));
}

/// One-line description of how the coordinator changed a worker's lane.
pub fn lane_change_summary(before: &[TodoItem], after: &[TodoItem]) -> String {
    let mut parts = Vec::new();
    let added: Vec<&str> = after
        .iter()
        .filter(|todo| !before.iter().any(|old| old.id == todo.id))
        .map(|todo| todo.content.as_str())
        .collect();
    let removed: Vec<&str> = before
        .iter()
        .filter(|todo| !after.iter().any(|new| new.id == todo.id))
        .map(|todo| todo.content.as_str())
        .collect();
    let changed: Vec<&str> = after
        .iter()
        .filter(|todo| {
            before
                .iter()
                .find(|old| old.id == todo.id)
                .is_some_and(|old| old != *todo)
        })
        .map(|todo| todo.content.as_str())
        .collect();
    for (label, items) in [("added", added), ("removed", removed), ("changed", changed)] {
        if !items.is_empty() {
            parts.push(format!("{label}: {}", items.join(", ")));
        }
    }
    if parts.is_empty() {
        "reordered".to_string()
    } else {
        parts.join("; ")
    }
}

#[cfg(test)]
mod lane_sync_tests;
