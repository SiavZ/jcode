// Purpose: Dispatch account, auth, applet, context, channel and direct message requests.
// Invariants: Pass the original request ID and sender to each handler and forward remaining work requests once.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/lightweight_messaging.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/client_comm_channels.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_comm_swarms.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/lightweight_work.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-protocol/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/lightweight_messaging.rs
// └── crates/jcode-app-core/src/server/client_lightweight_control.rs
use super::*;

pub(super) async fn dispatch(
    request: Request,
    context: LightweightControlContext<'_>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let LightweightControlContext {
        sessions,
        provider_template,
        swarm_members,
        swarms_by_id,
        shared_context,
        swarm_coordinators,
        file_touch,
        channel_subscriptions,
        channel_subscriptions_by_session,
        client_connections,
        event_history,
        event_counter,
        swarm_event_tx,
        soft_interrupt_queues,
        ..
    } = context;
    match request {
        // Scheduled delivery opens a one-shot connection and names the target
        // session explicitly. Reuse its live agent, not a new subscribed agent.
        Request::AccountUsage { id, .. } => {
            crate::server::account_usage::request(id, client_event_tx.clone());
        }
        Request::InvalidateOpenAiUsage { id, account_label } => {
            crate::server::provider_control::handle_invalidate_openai_usage(
                id,
                account_label,
                client_event_tx,
            )
            .await;
        }
        Request::InvalidateAnthropicUsage { id, account_label } => {
            crate::server::provider_control::handle_invalidate_anthropic_usage(
                id,
                account_label,
                client_event_tx,
            )
            .await;
        }
        Request::NotifyAuthChanged {
            id, provider, auth, ..
        } => {
            crate::server::provider_control::handle_notify_auth_changed_process_wide(
                id,
                provider,
                auth,
                provider_template,
                sessions,
                client_event_tx,
            )
            .await;
        }
        Request::Cancel {
            id,
            close: Some(session_id),
            ..
        } => {
            // An attach waits here until the wait is gone.
            let _reserved = sessions.reserve(&session_id).await;
            let attached = client_connections
                .read()
                .await
                .values()
                .any(|info| info.session_id == session_id);
            let mut reply = ServerEvent::Done { id };
            if !attached {
                crate::server::reload_recovery::recovery_turns::session_closed(&session_id);
                if let Err(error) = crate::server::swarm::cancel_session_turn(&session_id).await {
                    reply = ServerEvent::Error {
                        id,
                        message: format!("The session's waiting turn is still saved: {error:#}"),
                        retry_after_secs: None,
                        server_resumes: false,
                    };
                }
                crate::server::closed_session::end_loaded(&session_id, soft_interrupt_queues).await;
            }
            if client_event_tx.send(reply).is_err() {
                crate::logging::debug("Client disconnected before event delivery");
            }
        }
        Request::NotifySession {
            id,
            session_id,
            message,
        } => {
            handle_notify_session(
                id,
                session_id,
                message,
                NotifySessionContext {
                    sessions,
                    soft_interrupt_queues,
                    client_connections,
                    swarm_members,
                    swarms_by_id,
                    event_history,
                    event_counter,
                    swarm_event_tx,
                    client_event_tx,
                },
            )
            .await;
        }
        Request::AppletAction {
            id,
            session_id,
            instance,
            action,
            state,
            source_key,
        } => {
            handle_applet_action(
                id,
                session_id,
                instance,
                action,
                state,
                source_key,
                NotifySessionContext {
                    sessions,
                    soft_interrupt_queues,
                    client_connections,
                    swarm_members,
                    swarms_by_id,
                    event_history,
                    event_counter,
                    swarm_event_tx,
                    client_event_tx,
                },
            )
            .await;
        }
        Request::CloseApplet {
            id,
            session_id,
            instance,
        } => {
            handle_close_applet(id, session_id, instance, client_event_tx);
        }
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
        other => work::dispatch(other, context, client_event_tx).await,
    }
}
