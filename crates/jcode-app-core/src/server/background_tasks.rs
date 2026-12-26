// Purpose: Admit runtime deliveries and route completed or stalled tasks to attached clients, detached threads or agents.
// Invariants: Respect transfer ownership and avoid duplicate delivery after a successful or indeterminate T3 post.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/background_progress.rs
// ├── crates/jcode-app-core/src/server/background_task_event_tests.rs
// ├── crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/t3_thread_post.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_notification_tests.rs
// ├── crates/jcode-app-core/src/server/background_task_event_tests.rs
// ├── crates/jcode-app-core/src/server/background_wake_tests.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/release_races.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/live_context_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/fanout.rs
// ├── crates/jcode-app-core/src/server/t3_delivery_tests.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
use super::live_turn::{
    LiveTurnInput, LiveTurnSwarmContext, idle_live_agent, run_live_turn_if_idle,
    run_live_turn_if_idle_and, spawn_tracked_live_turn_with_images,
};
use super::state::SwarmEvent;
use super::{
    SessionAgents, SessionInterruptQueues, SwarmMember, fanout_session_event, truncate_detail,
};
use crate::message::{
    format_background_task_notification_markdown, format_background_task_progress_markdown,
};
use crate::protocol::{NotificationType, ServerEvent};
use jcode_agent_runtime::SoftInterruptSource;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::{RwLock, broadcast};

/// Publication before a transfer already owns a reservation in the bus
/// envelope. Publication during its fence is queued without one, so dispatch
/// waits and then checks durable ownership before touching runtime state.
pub(super) async fn admit_runtime_delivery(
    event: &crate::bus::BusEvent,
) -> Option<crate::runtime_activity::ActivityReservation> {
    let activity = match event.runtime_session_id() {
        Some(session) => {
            crate::runtime_activity::global()
                .enter_session(session)
                .await
        }
        None => crate::runtime_activity::global().enter_global().await,
    };
    if let Some(session) = event.runtime_session_id() {
        match super::group_transfer::read_transfer_lease(session) {
            Ok(None) => {}
            Ok(Some(lease)) if lease.is_here() => {}
            Ok(Some(_)) => return None,
            Err(error) => {
                crate::logging::warn(&format!(
                    "Cannot admit runtime callback for {session}: {error}"
                ));
                return None;
            }
        }
    }
    Some(activity)
}

use wake::{emit_external_wake, queue_named_wake};
pub(super) use wake::{host_starts_turns, wake_attached_host};

#[expect(
    clippy::too_many_arguments,
    reason = "background task completion needs session, interrupt, and swarm status state"
)]
pub(super) async fn dispatch_background_task_completion(
    task: &crate::bus::BackgroundTaskCompleted,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<VecDeque<SwarmEvent>>>,
    event_counter: &Arc<AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
) {
    let notification = format_background_task_notification_markdown(task);

    let attached = fanout_session_event(
        swarm_members,
        &task.session_id,
        ServerEvent::Notification {
            from_session: "background_task".to_string(),
            from_name: Some("background task".to_string()),
            notification_type: NotificationType::Message {
                scope: Some(
                    if task.notify {
                        "background_task"
                    } else {
                        "background_activity"
                    }
                    .to_string(),
                ),
                channel: None,
                tldr: None,
            },
            message: notification.clone(),
        },
    )
    .await
        != 0;
    if !attached {
        crate::logging::warn(&format!(
            "Failed to notify attached clients for background task completion on session {}",
            task.session_id
        ));
    }
    if !task.wake {
        return;
    }

    let swarm = LiveTurnSwarmContext::new(
        swarm_members,
        swarms_by_id,
        event_history,
        event_counter,
        swarm_event_tx,
    );
    // T3 closed the session and its `jcode acp` wake relay with it. The posted
    // message starts the T3 turn that delivers this completion, so the daemon
    // wakes the session itself only when the post definitely failed;
    // otherwise a re-attaching client would get it twice.
    if !attached && let Some(t3) = crate::session_env::t3_host_env(&task.session_id) {
        let (session_id, task_id) = (task.session_id.clone(), task.task_id.clone());
        let (sessions, queues) = (Arc::clone(sessions), Arc::clone(soft_interrupt_queues));
        let post = tokio::spawn(async move {
            // The thread's turn delivers it, so a reload must not wake for it too.
            let tasks = crate::background::global();
            if !tasks.set_wake_after_reload(&task_id, false).await {
                return;
            }
            if super::t3_thread_post::post(&session_id, &t3, &notification).await
                == super::t3_thread_post::PostOutcome::Failed
            {
                tasks.set_wake_after_reload(&task_id, true).await;
                wake_for_background_completion(
                    &session_id,
                    &task_id,
                    notification,
                    &sessions,
                    &queues,
                    swarm,
                )
                .await;
            }
        });
        #[cfg(test)]
        DETACHED_T3_POSTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task.session_id.clone(), post);
        #[cfg(not(test))]
        drop(post);
        return;
    }
    wake_for_background_completion(
        &task.session_id,
        &task.task_id,
        notification,
        sessions,
        soft_interrupt_queues,
        swarm,
    )
    .await;
}

/// Detached T3 posts by session, so tests can await one instead of sleeping.
#[cfg(test)]
pub(super) static DETACHED_T3_POSTS: std::sync::LazyLock<
    std::sync::Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
> = std::sync::LazyLock::new(Default::default);

/// Names the delivery of a task's completion in the queue and the transcript,
/// so that a second hand-over of it, by this daemon or the next, is dropped.
pub(super) fn completion_delivery(task_id: &str) -> String {
    format!("delivery_done_{task_id}")
}

async fn wake_for_background_completion(
    session_id: &str,
    task_id: &str,
    notification: String,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm: LiveTurnSwarmContext,
) {
    // During a reload this daemon is about to end, and a turn it starts now ends
    // with it. No client hands the record to a headless worker, but the next
    // daemon continues a turn of it that was cut off.
    let headless = {
        let members = swarm.members.read().await;
        let member = members.get(session_id);
        member.is_some_and(|member| member.is_headless)
    };
    if (host_starts_turns() || !headless)
        && crate::background::global().leave_wake_to_reload(task_id)
    {
        return;
    }
    if emit_external_wake(
        session_id,
        "background_task_completed",
        &notification,
        &swarm.members,
    )
    .await
    {
        return;
    }
    let delivery = completion_delivery(task_id);
    if let Some(agent) = idle_live_agent(session_id, sessions, &swarm.members).await {
        let input = LiveTurnInput {
            message: notification.clone(),
            images: Vec::new(),
            inline_html: false,
            system_reminder: Some("A background task for this session just finished. Review the completion message and continue if useful.".to_string()),
            display_role: Some(crate::session::StoredDisplayRole::System),
            status_detail: Some(truncate_detail(&notification, 120)).filter(|detail| !detail.is_empty()),
            delivery: Some(delivery.clone()),
        };
        if spawn_tracked_live_turn_with_images(session_id, agent, input, swarm.clone())
            .await
            .is_some()
        {
            return;
        }
    }
    // Also covers a turn that let go, and found nothing stranded, before this
    // queued: the queue is taken atomically, so it is delivered once.
    if !queue_named_wake(
        session_id,
        notification,
        SoftInterruptSource::BackgroundTask,
        Some(delivery),
        sessions,
        soft_interrupt_queues,
        swarm,
    )
    .await
    {
        crate::logging::warn(&format!(
            "Failed to deliver background task completion to session {session_id}"
        ));
    }
}

/// Deliver a stall-watchdog wake for a background task that has gone quiet.
///
/// Mirrors completion delivery: optionally notify attached clients, then wake
/// an idle agent or queue a soft interrupt for a busy one. The task is still
/// running; the message tells the agent to inspect and decide.
#[expect(
    clippy::too_many_arguments,
    reason = "background task stall delivery needs session, interrupt, and swarm status state"
)]
pub(super) async fn dispatch_background_task_stalled(
    task: &crate::bus::BackgroundTaskStalled,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<VecDeque<SwarmEvent>>>,
    event_counter: &Arc<AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
) {
    let notification = crate::message::format_background_task_stalled_markdown(task);

    if task.notify
        && fanout_session_event(
            swarm_members,
            &task.session_id,
            ServerEvent::Notification {
                from_session: "background_task".to_string(),
                from_name: Some("background task".to_string()),
                notification_type: NotificationType::Message {
                    scope: Some("background_task".to_string()),
                    channel: None,
                    tldr: None,
                },
                message: notification.clone(),
            },
        )
        .await
            == 0
    {
        crate::logging::warn(&format!(
            "Failed to notify attached clients for background task stall on session {}",
            task.session_id
        ));
    }

    let swarm = LiveTurnSwarmContext::new(
        swarm_members,
        swarms_by_id,
        event_history,
        event_counter,
        swarm_event_tx,
    );
    if task.wake
        && !emit_external_wake(
            &task.session_id,
            if task.elapsed_review { "background_task_elapsed_review" } else { "background_task_stalled" },
            &notification,
            swarm_members,
        )
        .await
        && !run_live_turn_if_idle(
            &task.session_id,
            &notification,
            Some(if task.elapsed_review {
                "Review elapsed runtime and diagnose any avoidable delay. Leave healthy work running without restarting it.".to_string()
            } else {
                "A background task for this session has produced no output or progress for its stall window. Inspect it and decide whether to keep waiting, fix it, or cancel it."
                    .to_string()
            }),
            sessions,
            swarm.clone(),
        )
        .await
        && !queue_wake(
            &task.session_id,
            notification.clone(),
            SoftInterruptSource::BackgroundTask,
            sessions,
            soft_interrupt_queues,
            swarm,
        )
        .await
    {
        crate::logging::warn(&format!(
            "Failed to deliver background task stall to session {}",
            task.session_id
        ));
    }
}

#[path = "background_wake.rs"]
mod wake;
pub(super) use wake::{
    deliver_wake_message, dispatch_lane_edited, dispatch_peer_message,
    dispatch_provider_turn_started, dispatch_swarm_await_completion, dispatch_swarm_worker_report,
    on_claude_code, queue_wake,
};

#[path = "background_progress.rs"]
mod progress;
#[cfg(test)]
use progress::{SWARM_TODO_ITEMS_CAP, update_active_todo_batch_progress, update_active_todo_tool};
pub(super) use progress::{
    compact_todo_items, dispatch_background_task_progress, dispatch_swarm_batch_progress,
    dispatch_swarm_output_tail, dispatch_swarm_runtime_status, dispatch_swarm_todo_progress,
    dispatch_swarm_tool_activity, dispatch_ui_activity, todo_runtime_projection,
};
#[cfg(test)]
#[path = "background_task_event_tests.rs"]
mod tests;
