// Purpose: Apply feature toggles, swarm membership changes, bookmarks and session titles.
// Invariants: Use committed metadata for rename broadcasts and surface persistence warnings without reporting a committed change as rejected.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session_list_cache.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_metadata_tests.rs
// └── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "set feature mutates agent state, persistence, swarm/session metadata, and client notifications together"
)]
pub(in crate::server) async fn handle_set_feature(
    id: u64,
    feature: FeatureToggle,
    enabled: bool,
    agent: &Arc<Mutex<Agent>>,
    client_session_id: &str,
    _friendly_name: &Option<String>,
    swarm_enabled: &mut bool,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    match feature {
        FeatureToggle::Memory => {
            let mut agent_guard = agent.lock().await;
            agent_guard.set_memory_enabled(enabled);
            drop(agent_guard);
            if !enabled {
                crate::memory::clear_pending_memory(client_session_id);
            }
            crate::runtime_memory_log::emit_event(
                crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                    "memory_feature_toggled",
                    if enabled {
                        "memory_feature_enabled"
                    } else {
                        "memory_feature_disabled"
                    },
                )
                .with_session_id(client_session_id.to_string())
                .force_attribution(),
            );
            if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                crate::logging::debug("Client disconnected before event delivery");
            }
        }
        FeatureToggle::Autoreview => {
            let mut agent_guard = agent.lock().await;
            match agent_guard.set_autoreview_enabled(enabled) {
                Ok(()) => {
                    if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                        crate::logging::debug("Client disconnected before event delivery");
                    }
                }
                Err(error) => {
                    if client_event_tx
                        .send(ServerEvent::Error {
                            id,
                            message: crate::util::format_error_chain(&error),
                            retry_after_secs: None,
                            server_resumes: false,
                        })
                        .is_err()
                    {
                        crate::logging::debug("Client disconnected before event delivery");
                    }
                }
            }
        }
        FeatureToggle::Autojudge => {
            let mut agent_guard = agent.lock().await;
            match agent_guard.set_autojudge_enabled(enabled) {
                Ok(()) => {
                    if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                        crate::logging::debug("Client disconnected before event delivery");
                    }
                }
                Err(error) => {
                    if client_event_tx
                        .send(ServerEvent::Error {
                            id,
                            message: crate::util::format_error_chain(&error),
                            retry_after_secs: None,
                            server_resumes: false,
                        })
                        .is_err()
                    {
                        crate::logging::debug("Client disconnected before event delivery");
                    }
                }
            }
        }
        FeatureToggle::Swarm => {
            if *swarm_enabled == enabled {
                if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                    crate::logging::debug("Client disconnected before event delivery");
                }
                return;
            }
            *swarm_enabled = enabled;

            let (old_swarm_id, working_dir) = {
                let mut members = swarm_members.write().await;
                if let Some(member) = members.get_mut(client_session_id) {
                    let old = member.swarm_id.clone();
                    let wd = member.working_dir.clone();
                    member.swarm_enabled = enabled;
                    if !enabled {
                        member.swarm_id = None;
                        member.role = "agent".to_string();
                    }
                    (old, wd)
                } else {
                    (None, None)
                }
            };

            if let Some(ref old_id) = old_swarm_id {
                remove_session_from_swarm(
                    client_session_id,
                    old_id,
                    swarm_members,
                    swarms_by_id,
                    swarm_coordinators,
                    swarm_plans,
                )
                .await;
                remove_session_channel_subscriptions(
                    client_session_id,
                    channel_subscriptions,
                    channel_subscriptions_by_session,
                )
                .await;
            }

            if enabled {
                drop(working_dir);
                let new_swarm_id = swarm_id_for_session(client_session_id);
                if let Some(ref id) = new_swarm_id {
                    {
                        let mut swarms = swarms_by_id.write().await;
                        swarms
                            .entry(id.clone())
                            .or_insert_with(HashSet::new)
                            .insert(client_session_id.to_string());
                    }

                    {
                        let mut members = swarm_members.write().await;
                        if let Some(member) = members.get_mut(client_session_id) {
                            member.swarm_id = Some(id.clone());
                            member.role = "agent".to_string();
                        }
                    }

                    broadcast_swarm_status(id, swarm_members, swarms_by_id).await;
                    let swarm_state = SwarmState {
                        members: Arc::clone(swarm_members),
                        swarms_by_id: Arc::clone(swarms_by_id),
                        plans: Arc::clone(swarm_plans),
                        coordinators: Arc::clone(swarm_coordinators),
                    };
                    persist_swarm_state_for(id, &swarm_state).await;
                } else {
                    if client_event_tx
                        .send(ServerEvent::SwarmStatus {
                            members: Vec::new(),
                        })
                        .is_err()
                    {
                        crate::logging::debug("Client disconnected before event delivery");
                    }
                }
            } else {
                if client_event_tx
                    .send(ServerEvent::SwarmStatus {
                        members: Vec::new(),
                    })
                    .is_err()
                {
                    crate::logging::debug("Client disconnected before event delivery");
                }
            }

            if client_event_tx.send(ServerEvent::Done { id }).is_err() {
                crate::logging::debug("Client disconnected before event delivery");
            }
        }
    }
}

/// Bookmark or unbookmark the session. A save label is the name the user chose,
/// so it doubles as the session title and is announced like a rename.
pub(in crate::server) async fn handle_set_session_saved(
    id: u64,
    saved: bool,
    label: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let result = agent
        .lock()
        .await
        .set_session_saved_with_receipt(saved, label.clone());
    let outcome = match result {
        Ok((_, outcome)) => outcome,
        Err(error) => {
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: crate::util::format_error_chain(&error),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };
    if let Some(warning) = outcome.maintenance_warning()
        && client_event_tx
            .send(ServerEvent::Notification {
                from_session: client_session_id.to_string(),
                from_name: Some("session metadata".into()),
                notification_type: NotificationType::Message {
                    scope: None,
                    channel: None,
                    tldr: None,
                },
                message: format!(
                    "Session bookmark change applied, but checkpoint maintenance failed: {warning}"
                ),
            })
            .is_err()
    {
        crate::logging::debug("Client disconnected before event delivery");
    }
    crate::session_list_cache::invalidate();
    let label = label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty());
    if saved && label.is_some() {
        let (session_id, display_title) = {
            let agent = agent.lock().await;
            (
                agent.session_id().to_string(),
                agent.session_display_title_or_name(),
            )
        };
        broadcast_session_renamed(
            swarm_members,
            client_session_id,
            client_event_tx,
            ServerEvent::SessionRenamed {
                session_id,
                title: label.map(ToOwned::to_owned),
                display_title,
            },
        )
        .await;
    }
    if client_event_tx.send(ServerEvent::Done { id }).is_err() {
        crate::logging::debug("Client disconnected before event delivery");
    }
}

async fn broadcast_session_renamed(
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_session_id: &str,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    event: ServerEvent,
) -> usize {
    let ServerEvent::SessionRenamed { session_id, .. } = &event else {
        return 0;
    };
    let renamed_session_id = session_id.clone();
    let mut delivered =
        fanout_session_event(swarm_members, &renamed_session_id, event.clone()).await;
    if renamed_session_id != client_session_id {
        delivered += fanout_session_event(swarm_members, client_session_id, event.clone()).await;
    }
    if delivered == 0 && client_event_tx.send(event).is_err() {
        crate::logging::debug("Client disconnected before event delivery");
    }
    delivered
}

pub(in crate::server) async fn handle_rename_session(
    id: u64,
    title: Option<String>,
    agent: &Arc<Mutex<Agent>>,
    client_session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let started = Instant::now();
    let normalized_title = title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(ToOwned::to_owned);
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "rename_start".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
            (
                "title_chars",
                normalized_title
                    .as_ref()
                    .map(|title| title.chars().count().to_string())
                    .unwrap_or_else(|| "0".to_string()),
            ),
        ],
    );

    let (renamed_session_id, display_title) = {
        let mut agent_guard = agent.lock().await;
        match agent_guard.rename_session_title_with_receipt(normalized_title.clone()) {
            Ok((display_title, outcome)) => {
                if let Some(warning) = outcome.maintenance_warning()
                && client_event_tx.send(ServerEvent::Notification {
                        from_session: client_session_id.to_string(),
                        from_name: Some("session metadata".into()),
                        notification_type: NotificationType::Message {
                            scope: None,
                            channel: None,
                            tldr: None,
                        },
                        message: format!(
                            "Session rename applied, but checkpoint maintenance failed: {warning}"
                        ),
                    }).is_err() { crate::logging::debug("Client disconnected before event delivery"); }
                (agent_guard.session_id().to_string(), display_title)
            }
            Err(error) => {
                crate::logging::event_warn(
                    "SESSION_LIFECYCLE",
                    vec![
                        ("phase", "rename_error".to_string()),
                        ("request_id", id.to_string()),
                        ("session_id", client_session_id.to_string()),
                        ("error", crate::util::format_error_chain(&error)),
                        ("elapsed_ms", started.elapsed().as_millis().to_string()),
                    ],
                );
                if client_event_tx
                    .send(ServerEvent::Error {
                        id,
                        message: crate::util::format_error_chain(&error),
                        retry_after_secs: None,
                        server_resumes: false,
                    })
                    .is_err()
                {
                    crate::logging::debug("Client disconnected before event delivery");
                }
                return;
            }
        }
    };

    crate::session_list_cache::invalidate();
    let event = ServerEvent::SessionRenamed {
        session_id: renamed_session_id.clone(),
        title: normalized_title,
        display_title,
    };
    let delivered =
        broadcast_session_renamed(swarm_members, client_session_id, client_event_tx, event).await;
    if client_event_tx.send(ServerEvent::Done { id }).is_err() {
        crate::logging::debug("Client disconnected before event delivery");
    }
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "rename_done".to_string()),
            ("request_id", id.to_string()),
            ("session_id", renamed_session_id),
            ("client_session_id", client_session_id.to_string()),
            ("delivered", delivered.to_string()),
            ("elapsed_ms", started.elapsed().as_millis().to_string()),
        ],
    );
}
