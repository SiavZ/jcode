//! Purpose: Route attached context, channel, membership and status requests.
//! Invariants: Use the requesting session and shared subscription indexes. Member waits retain their runtime and reply channel.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
//! ├── crates/jcode-app-core/src/server/client_comm.rs
//! ├── crates/jcode-app-core/src/server/client_comm_swarms.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
//! ├── crates/jcode-app-core/src/server/comm_await.rs
//! └── crates/jcode-app-core/src/server/comm_sync.rs
use super::*;

pub(super) async fn dispatch(
    request: Request,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    context: &LightweightControlContext<'_>,
) -> Result<Dispatch> {
    let LightweightControlContext {
        sessions,
        swarm_members,
        swarms_by_id,
        shared_context,
        swarm_plans,
        swarm_coordinators,
        file_touch,
        channel_subscriptions,
        channel_subscriptions_by_session,
        client_connections,
        event_history,
        event_counter,
        swarm_event_tx,
        soft_interrupt_queues,
        await_members_runtime,
        ..
    } = *context;
    match request {
        Request::CommShare {
            id,
            session_id: req_session_id,
            key,
            value,
            append,
        } => {
            handle_comm_share(
                id,
                req_session_id,
                key,
                value,
                append,
                client_event_tx,
                swarm_members,
                swarms_by_id,
                shared_context,
                event_history,
                event_counter,
                swarm_event_tx,
            )
            .await;
        }

        Request::CommRead {
            id,
            session_id: req_session_id,
            key,
        } => {
            handle_comm_read(
                id,
                req_session_id,
                key,
                client_event_tx,
                swarm_members,
                shared_context,
            )
            .await;
        }

        Request::CommMessage {
            id,
            from_session,
            message,
            to_session,
            channel,
            delivery,
            wake,
            tldr,
            to_swarm,
            require_target,
        } => {
            handle_comm_message(
                id,
                from_session,
                message,
                to_session,
                channel,
                delivery,
                wake,
                tldr,
                to_swarm,
                require_target,
                client_event_tx,
                sessions,
                soft_interrupt_queues,
                swarm_members,
                swarms_by_id,
                channel_subscriptions,
                event_history,
                event_counter,
                swarm_event_tx,
                client_connections,
            )
            .await;
        }

        Request::CommList {
            id,
            session_id: req_session_id,
        } => {
            handle_comm_list(
                id,
                req_session_id,
                client_event_tx,
                swarm_members,
                swarms_by_id,
                file_touch,
                sessions,
                client_connections,
            )
            .await;
        }

        Request::CommListSwarms {
            id,
            session_id: req_session_id,
        } => {
            handle_comm_list_swarms(
                id,
                req_session_id,
                client_event_tx,
                swarm_members,
                swarms_by_id,
                swarm_coordinators,
            )
            .await;
        }

        Request::CommSetSwarmLabel {
            id,
            session_id: req_session_id,
            label,
        } => {
            handle_comm_set_swarm_label(
                id,
                req_session_id,
                label,
                client_event_tx,
                swarm_members,
                swarms_by_id,
                swarm_coordinators,
                event_history,
                event_counter,
                swarm_event_tx,
            )
            .await;
        }

        Request::CommListChannels {
            id,
            session_id: req_session_id,
        } => {
            handle_comm_list_channels(
                id,
                req_session_id,
                client_event_tx,
                swarm_members,
                channel_subscriptions,
            )
            .await;
        }

        Request::CommChannelMembers {
            id,
            session_id: req_session_id,
            channel,
        } => {
            handle_comm_channel_members(
                id,
                req_session_id,
                channel,
                client_event_tx,
                swarm_members,
                channel_subscriptions,
            )
            .await;
        }

        Request::CommSummary {
            id,
            session_id: req_session_id,
            target_session,
            limit,
        } => {
            handle_comm_summary(
                id,
                req_session_id,
                target_session,
                limit,
                sessions,
                swarm_members,
                client_event_tx,
            )
            .await;
        }

        Request::CommStatus {
            id,
            session_id: req_session_id,
            target_session,
        } => {
            handle_comm_status(
                id,
                req_session_id,
                target_session,
                sessions,
                swarm_members,
                client_connections,
                file_touch,
                client_event_tx,
            )
            .await;
        }

        Request::CommPlanStatus {
            id,
            session_id: req_session_id,
        } => {
            handle_comm_plan_status(
                id,
                req_session_id,
                swarm_members,
                swarm_plans,
                client_event_tx,
            )
            .await;
        }

        Request::CommReadContext {
            id,
            session_id: req_session_id,
            target_session,
        } => {
            handle_comm_read_context(
                id,
                req_session_id,
                target_session,
                sessions,
                swarm_members,
                client_event_tx,
            )
            .await;
        }

        Request::CommSubscribeChannel {
            id,
            session_id: req_session_id,
            channel,
        } => {
            handle_comm_subscribe_channel(
                id,
                req_session_id,
                channel,
                client_event_tx,
                swarm_members,
                channel_subscriptions,
                channel_subscriptions_by_session,
                event_history,
                event_counter,
                swarm_event_tx,
            )
            .await;
        }

        Request::CommUnsubscribeChannel {
            id,
            session_id: req_session_id,
            channel,
        } => {
            handle_comm_unsubscribe_channel(
                id,
                req_session_id,
                channel,
                client_event_tx,
                swarm_members,
                channel_subscriptions,
                channel_subscriptions_by_session,
                event_history,
                event_counter,
                swarm_event_tx,
            )
            .await;
        }

        Request::CommAwaitMembers {
            id,
            session_id: req_session_id,
            target_status,
            session_ids: requested_ids,
            mode,
            timeout_secs,
            background,
            notify,
            wake,
        } => {
            handle_comm_await_members(
                id,
                req_session_id,
                target_status,
                requested_ids,
                mode,
                timeout_secs,
                background,
                notify,
                wake,
                CommAwaitMembersContext {
                    client_event_tx,
                    swarm_members,
                    swarms_by_id,
                    swarm_event_tx,
                    await_members_runtime,
                },
            )
            .await;
        }

        _ => unreachable!("only swarm requests are dispatched here"),
    }
    Ok(Dispatch::Handled)
}
