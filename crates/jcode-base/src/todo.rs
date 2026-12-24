// Purpose: Save canonical worker todos and mirror edits between linked coordinator and worker lanes.
// Invariants: Persist both lane links and mirror through non-recursive writes while retaining worker wait state and guarding stale links.
// Outbound module/file tree:
// crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/poke_guard.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/todo.rs
// ├── ./crates/jcode-app-core/src/{agent.rs, serverless_todos.rs} ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs}
// ├── ./crates/jcode-app-core/src/agent/{messages.rs, swarm_reminder_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs} ./crates/jcode-app-core/src/agent_tests/{checkpoint_input.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{interleave.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/mobile_push/{payload.rs}
// ├── ./crates/jcode-app-core/src/overnight/{supervisor.rs} ./crates/jcode-app-core/src/server/{background_progress.rs}
// ├── ./crates/jcode-app-core/src/server/{background_task_event_tests.rs, client_actions_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_socket_tests.rs, client_state_tests.rs, client_writer.rs}
// ├── ./crates/jcode-app-core/src/server/{history_timing.rs, runtime_ssh_loops.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot.rs, swarm_todo_link.rs, turn_failover_helpers_01.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{continuations.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{commands.rs, followups.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, worker_lanes.rs, workflow.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_owner_tests/{status.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/tests/{assignments.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{completion.rs, handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm/{hosted_tools.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{swarm_part_01.rs, swarm_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm_tests/{hosted_workers.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{workers.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{assign_next.rs, messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{results.rs} ./crates/jcode-app-core/src/tool/{todo.rs}
// ├── ./crates/jcode-app-core/src/tool/{todo_execution_tests.rs, todo_quality_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/todo/{assessment.rs, execution.rs, input.rs}
// ├── ./crates/jcode-app-core/src/tool/todo_tests/{completion.rs, histories.rs, parsing.rs, plan_writes.rs, schema.rs}
// ├── ./crates/jcode-base/src/bus/{payloads.rs} ./crates/jcode-base/src/{lib.rs, mobile_sync_helpers_01.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_tests_additional_tests.rs, process_title.rs, todo_native_tests.rs}
// ├── ./crates/jcode-base/src/mobile_sync/background_tests/{sidecar_refresh.rs} ./crates/jcode-base/src/mobile_sync/{http.rs}
// ├── ./crates/jcode-base/src/todo/{lane_sync_tests.rs} ./crates/jcode-tui/src/tui/app/{commands.rs, commands_improve.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review.rs, observe.rs, prompt_history_peer.rs, remote_stall_guard_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay_export_tests.rs, todo_completion.rs, todos_remote_cache.rs, todos_view_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{poke.rs} ./crates/jcode-tui/src/tui/app/commands/poke/{todos.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_improve/{prompts.rs} ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{ssh_loop_followup_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{planning_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{injections.rs} ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{auto_poke_cycles.rs, background_todo_dependencies.rs, checkpoint_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{final_response_followup.rs, prompt_history_peer_owner.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_additional_tests.rs, remote_reload_followup_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{state_model_poke_03_additional_tests.rs, state_model_poke_03_turn_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_card.rs, todo_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/{finished_cycles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{improvement_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{interrupted_followups.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{overload_replay.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{credential_breaker.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{composer_shortcuts.rs, local_submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_recovery/{remote_reconciliation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{session_commands_ui.rs, todo_confidence.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{pinned_layout.rs, todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/todo_completion/{report.rs} ./crates/jcode-tui/src/tui/app/todos_view/{payload.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/tests/{native.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_assessment_update_tests.rs, todo_assessment_updates.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_card_details.rs, todo_card_status.rs, todo_card_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_completion.rs, todo_dependency_tests.rs, todo_items.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_outcome_tests.rs, todo_palette.rs, todo_payload.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_tool_output_tests.rs} ./crates/jcode-tui/src/tui/{ui_todo_changes.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_todo_stages.rs, ui_todo_stages_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_changes/{tests.rs} ./crates/jcode-tui/src/tui/ui_todo_stages/{agents.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_stages/{lane_heading.rs, lane_row.rs, lane_status.rs, phase_pips.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_stages_tests/{blockers.rs, live_status.rs} ./src/cli/commands/{run_agent.rs}
// ├── ./src/cli/commands/{run_ndjson.rs, run_output.rs, todo_followup.rs} ./src/cli/commands/tests/{auto_poke_followups.rs}
// ├── ./src/cli/commands/tests/{fixtures.rs, one_shot_sessions.rs, run_dependencies.rs}
// └── ./src/cli/commands/todo_followup/{gate_review.rs, todo_state.rs} ./src/cli/{commands_tests.rs}
//! Todo persistence plus a re-export of the shared pure policy in
//! `jcode-todo-policy`, so existing `crate::todo::*` callers are unchanged.

use crate::storage;
use anyhow::Result;
use jcode_todo_policy::store::{TodoFile, todo_file_path};
use std::path::PathBuf;

pub use jcode_todo_policy::*;

mod persistence;
mod snapshot;
pub use persistence::*;
pub use snapshot::*;

#[cfg(test)]
#[path = "todo_native_tests.rs"]
mod native_tests;

mod poke_guard;
pub use poke_guard::{AutoPokeGuard, TOOL_FREE_POKE_NOTICE};

/// Move the todo view with the conversation, but not the parent's live links.
/// Background waits and worker assignments point at process-owned tasks and
/// session ids that the fork cannot resume.
pub fn copy_fork_todo_state(parent_session_id: &str, child_session_id: &str) -> anyhow::Result<()> {
    let mut todos = load_todos(parent_session_id)?;
    for todo in &mut todos {
        todo.waiting_on.clear();
        todo.waiting_reason = None;
        todo.assigned_to = None;
    }
    for ((_, source), (_, dest)) in fork_sidecars(parent_session_id)?
        .into_iter()
        .zip(fork_sidecars(child_session_id)?)
    {
        if source.is_file() {
            if let Some(dir) = dest.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::copy(source, dest)?;
        }
    }
    // Publish and refresh the indexed title only once all metadata is visible.
    save_todos(child_session_id, &todos)
}

/// Durable todo metadata for forks and cloud transport. Never copy lane links.
pub fn fork_sidecars(session_id: &str) -> Result<[(&'static str, PathBuf); 5]> {
    let home = storage::jcode_dir()?;
    let path = |file| todo_file_path(&home, session_id, file);
    Ok([
        ("todo-plan.json", path(TodoFile::Plan)),
        ("todo-goals.json", path(TodoFile::Goals)),
        ("todo-review.json", path(TodoFile::ReviewState)),
        ("todo-observations.json", path(TodoFile::GateObservations)),
        (
            "todo-cancellations.json",
            store::cancellation_path(&home, session_id)?,
        ),
    ])
}

// UI snapshots tolerate decode failures, but an edit must never interpret a
// damaged plan as an invitation to replace it with a single new lane.
fn load_for_update(session_id: &str) -> Result<Vec<TodoItem>> {
    let path = todo_path(session_id)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    storage::read_json(&path)
}

/// Fails when stored todos or goals exist but cannot be read. The tolerant
/// loaders report those as empty.
pub fn ensure_readable(session_id: &str) -> Result<()> {
    load_for_update(session_id)?;
    let goals = todo_file_path(&storage::jcode_dir()?, session_id, TodoFile::Goals);
    if goals.try_exists()? {
        storage::read_json::<Vec<TodoGoal>>(&goals)?;
    }
    Ok(())
}

/// One writer per swarm, including workers replacing their own lane. Atomic
/// JSON renames alone do not protect a read-modify-write, and locking the
/// replaced file would leave the next reader locking a different inode.
/// Only hold this across synchronous store operations, never a launch or await.
pub struct TodoWrite<'a> {
    session_id: &'a str,
    _lock: std::fs::File,
}

impl<'a> TodoWrite<'a> {
    pub fn lock(session_id: &'a str) -> Result<Self> {
        let links = load_lane_links(session_id)?;
        let owner = links
            .iter()
            .find(|link| link.worker == session_id)
            .map_or(session_id, |link| link.coordinator.as_str());
        let dir = storage::jcode_dir()?.join("todos");
        storage::ensure_dir(&dir)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(todo_path(owner)?.with_extension("lock"))?;
        lock.lock()?;
        Ok(Self {
            session_id,
            _lock: lock,
        })
    }

    pub fn load(&self) -> Result<Vec<TodoItem>> {
        load_for_update(self.session_id)
    }

    pub fn save(&self, todos: &[TodoItem]) -> Result<()> {
        self.persist(todos, None)
    }

    /// A spawn adds tasks or assigns ownership in exactly one lane. Avoid
    /// scanning the full plan and reading a worker file for every old lane.
    pub fn save_lane(&self, todos: &[TodoItem], lane: &str) -> Result<()> {
        self.persist(todos, Some(lane))
    }

    fn persist(&self, todos: &[TodoItem], lane: Option<&str>) -> Result<()> {
        let mut links = load_lane_links(self.session_id)?;
        if let Some(lane) = lane {
            links.retain(|link| link.worker == self.session_id || link.lane == lane);
        }
        let canonical;
        let todos = if links.iter().any(|link| link.worker == self.session_id) {
            canonical =
                store::canonicalize_worker_todos(&storage::jcode_dir()?, self.session_id, todos);
            &canonical[..]
        } else {
            todos
        };
        write_todos(self.session_id, todos)?;
        sync_lanes_after_save(self.session_id, todos, &links);
        Ok(())
    }

    pub fn link_worker(&self, worker: &str, lane: &str) -> Result<Vec<TodoItem>> {
        link_worker_lane_locked(self.session_id, worker, lane)
    }
}

/// Save a session's todos and mirror the change across any swarm lane links.
pub fn save_todos(session_id: &str, todos: &[TodoItem]) -> Result<()> {
    TodoWrite::lock(session_id)?.save(todos)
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

// A worker with unreadable metadata must not choose an independent lock or
// overwrite the coordinator's other links. Hosted session IDs can contain ':'.
fn load_lane_links(session_id: &str) -> Result<Vec<stages::LaneLink>> {
    let is_component =
        |id: &str| std::path::Path::new(id).file_name() == Some(std::ffi::OsStr::new(id));
    anyhow::ensure!(is_component(session_id), "Invalid todo session ID");
    let path = todo_state_path(session_id, TodoFile::LaneLinks)?;
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let links: Vec<stages::LaneLink> = storage::read_json(&path)?;
    anyhow::ensure!(
        links
            .iter()
            .all(|l| is_component(&l.coordinator) && is_component(&l.worker)),
        "Invalid todo lane link"
    );
    Ok(links)
}

fn save_lane_links(session_id: &str, links: &[stages::LaneLink]) -> Result<()> {
    storage::write_json_fast(&todo_state_path(session_id, TodoFile::LaneLinks)?, links)
}

/// Give `worker` ownership of `lane` from `coordinator`'s todo list: seed the
/// worker's todos with the lane and record the link on both sides. Returns the
/// seeded todos (empty when the lane no longer exists).
pub fn link_worker_lane(coordinator: &str, worker: &str, lane: &str) -> Result<Vec<TodoItem>> {
    TodoWrite::lock(coordinator)?.link_worker(worker, lane)
}

fn link_worker_lane_locked(coordinator: &str, worker: &str, lane: &str) -> Result<Vec<TodoItem>> {
    anyhow::ensure!(
        coordinator != worker,
        "A coordinator cannot own its own worker link"
    );
    let seeded = stages::lane_todos_for_worker(&load_for_update(coordinator)?, lane);
    if seeded.is_empty() {
        return Ok(seeded);
    }
    let link = stages::LaneLink {
        coordinator: coordinator.to_string(),
        worker: worker.to_string(),
        lane: lane.to_string(),
    };
    // Stage the worker first. A failed seed must not displace the current
    // owner in the coordinator's link index.
    let mut root_links = load_lane_links(coordinator)?;
    let mut worker_links = load_lane_links(worker)?;
    root_links.retain(|old| {
        !(old.coordinator == coordinator && (old.lane == lane || old.worker == worker))
    });
    worker_links.retain(|old| old.worker != worker);
    worker_links.push(link.clone());
    root_links.push(link);
    write_todos(worker, &seeded)?;
    save_lane_links(worker, &worker_links)?;
    save_lane_links(coordinator, &root_links)?;
    Ok(seeded)
}

pub fn is_lane_worker(session_id: &str) -> bool {
    load_lane_links(session_id)
        .is_ok_and(|links| links.iter().any(|link| link.worker == session_id))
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
fn sync_lanes_after_save(session_id: &str, todos: &[TodoItem], links: &[stages::LaneLink]) {
    for link in links {
        // A retired worker may still have its old local link. Its final save
        // must not take the lane back from the replacement.
        let other = if link.worker == session_id {
            &link.coordinator
        } else {
            &link.worker
        };
        match load_lane_links(other) {
            Ok(peers) if peers.contains(link) => {}
            Ok(_) => continue,
            Err(error) => {
                crate::logging::warn(&format!("Cannot check todo lane ownership: {error}"));
                continue;
            }
        }
        let result = if link.worker == session_id {
            load_for_update(&link.coordinator).and_then(|coordinator_todos| {
                match stages::merge_worker_lane(&coordinator_todos, link, todos) {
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
            load_for_update(&link.worker).and_then(|current| {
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
