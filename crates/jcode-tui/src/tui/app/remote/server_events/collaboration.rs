// Purpose: Apply session images, side panels, todos and swarm status or plan snapshots.
// Invariants: Filter status transitions to the visible subtree and preserve replay ownership when saving snapshots.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/collaboration.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_plan_core.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_status_core.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
use super::*;

pub(super) fn handle(app: &mut App, event: ServerEvent, remote: &impl RemoteEventState) -> bool {
    match event {
        ServerEvent::SidePaneImages { session_id, images } => {
            if app.remote_session_id.as_deref() != Some(session_id.as_str()) {
                crate::logging::info(&format!(
                    "SidePaneImages: ignoring {} live image(s) for inactive session {}",
                    images.len(),
                    session_id
                ));
                return false;
            }
            if images.is_empty() {
                return false;
            }
            // Append the freshly-produced images so the inline transcript
            // updates immediately, without waiting for the next full History
            // reload. A later History payload replaces this list wholesale.
            let added = images.len();
            app.append_live_inline_images(images);
            crate::logging::info(&format!(
                "SidePaneImages: appended {} live inline image(s) (total={}) session={}",
                added,
                app.remote_side_pane_images.len(),
                session_id
            ));
            true
        }
        ServerEvent::SidePanelState { snapshot } => {
            app.set_side_panel_snapshot(snapshot);
            false
        }
        ServerEvent::Todos {
            session_id,
            payload,
            pushes,
        } => crate::tui::app::remote::server_event_handlers::handle_todos(
            app, remote, session_id, payload, pushes,
        ),
        ServerEvent::SwarmStatus { members } => {
            if app.swarm_enabled {
                // Surface member lifecycle transitions (done/failed/blocked/
                // stopped) as a status notice, the same way plan syncs are
                // surfaced. Diff within the subtree this session manages (the
                // same scoping the inline strip uses), so agents belonging to
                // other sessions in a shared swarm stay silent.
                let self_id = if app.is_remote {
                    app.remote_session_id.clone()
                } else {
                    Some(app.session.id.clone())
                };
                if let Some(self_id) = self_id.as_deref() {
                    let prev = app_mod::tui_state::filter_inline_swarm_subtree(
                        &app.remote_swarm_members,
                        self_id,
                    );
                    let next = app_mod::tui_state::filter_inline_swarm_subtree(&members, self_id);
                    if let Some(notice) = swarm_status_transition_notice(&prev, &next) {
                        app.set_status_notice(notice);
                    }
                }
                app.remote_swarm_members = members;
                app.remote_swarm_members_received_at = Some(std::time::Instant::now());
                persist_swarm_status_snapshot(app);
            } else {
                app.remote_swarm_members.clear();
            }
            // The dedicated swarm page and strip render directly from this live
            // snapshot. The transcript uses its own stable summary signature, so
            // do not bump the global message version for output-tail, timer, todo,
            // or tool-progress updates.
            true
        }
        ServerEvent::SwarmPlan {
            swarm_id,
            version,
            items,
            participants,
            reason,
            summary,
            ..
        } => {
            // Drop stale out-of-order broadcasts. Server-side plan mutations
            // snapshot under the lock but send after releasing it, so two
            // racing mutations can deliver an older version after a newer
            // one; applying it would regress both the snapshot state and the
            // inline diagram. Same-swarm version regressions are ignored,
            // except near v1 (a deleted-and-recreated plan restarts its
            // version counter and must still render).
            let stale_regression = app.swarm_plan_swarm_id.as_deref() == Some(swarm_id.as_str())
                && app
                    .swarm_plan_version
                    .is_some_and(|current| version < current)
                && version > 2;
            if !stale_regression {
                let snapshot = RemoteSwarmPlanSnapshot {
                    swarm_id: swarm_id.clone(),
                    version,
                    items: items.clone(),
                    participants: participants.clone(),
                    reason: reason.clone(),
                    summary,
                };
                let notice = snapshot.status_notice();
                app.swarm_plan_swarm_id = Some(snapshot.swarm_id.clone());
                app.swarm_plan_version = Some(snapshot.version);
                app.swarm_plan_items = snapshot.items.clone();
                persist_swarm_plan_snapshot(
                    app,
                    snapshot.swarm_id,
                    snapshot.version,
                    snapshot.items,
                    snapshot.participants,
                    snapshot.reason,
                );
                app.set_status_notice(notice);
            }
            false
        }
        ServerEvent::SwarmPlanProposal {
            swarm_id,
            proposer_session,
            proposer_name,
            summary,
            ..
        } => {
            let proposer =
                proposer_name.unwrap_or_else(|| proposer_session.chars().take(8).collect());
            let message = format!(
                "Plan proposal received in swarm {}\nFrom: {}\nSummary: {}",
                swarm_id, proposer, summary
            );
            app.push_display_message(DisplayMessage::system(message.clone()));
            persist_replay_display_message(app, "system", None, &message);
            app.set_status_notice("Plan proposal received");
            false
        }

        _ => false,
    }
}
