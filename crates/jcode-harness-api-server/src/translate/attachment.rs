// Purpose: Establish attachment identity from state replies and translate fork and MCP readiness events.
// Invariants: Only matching state replies establish identity. Queued readiness retains its source session.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/metadata.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs

use super::*;

impl BridgeState {
    pub(super) fn state_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let session_id = event["session_id"].as_str().unwrap_or("").to_string();
        let id = event["id"].as_u64().unwrap_or(0);
        if let Some((state_id, api_id, requested_session)) = &self.pending_attach_id
            && *state_id == id
            && requested_session
                .as_deref()
                .is_none_or(|requested| requested == session_id)
        {
            let api_id = *api_id;
            self.owns_attachment &= !session_id.is_empty();
            self.pending_attach_id = None;
            self.pending_attach_subscribe_id = None;
            // `state` snapshots can also be broadcast for other live
            // sessions. Only the reply correlated with this connection's
            // attach request establishes its identity. Otherwise opening
            // a second panel can retarget the first panel's bridge and
            // make its next command fail with a wrong-session error.
            if !session_id.is_empty() {
                if self
                    .session_id
                    .as_ref()
                    .is_some_and(|old| old != &session_id)
                {
                    self.available_models.clear();
                    self.available_routes.clear();
                    self.current_model = None;
                    self.current_provider = None;
                    self.current_effort = None;
                    self.current_credential = None;
                    self.current_account = None;
                    self.model_catalog_loaded = false;
                }
                if self.session_id.as_deref() != Some(&session_id) {
                    self.turn_stop_reason = None;
                    self.turn_usage = Default::default();
                    self.text_message_id = None;
                    self.text_attempt.clear();
                }
                self.session_id = Some(session_id.clone());
            }
            let fresh_activity =
                self.pending_activity_snapshots.remove(&id) == Some(self.activity_version);
            if fresh_activity {
                self.observed_turn_active = event["is_processing"].as_bool().unwrap_or(false);
            }
            let metadata = Self::resolve_session_metadata(&session_id);
            // New sessions persist nothing until the first prompt.
            let working_dir = metadata
                .as_ref()
                .and_then(|metadata| metadata.working_dir.clone())
                .or_else(|| self.pending_create_dir.take())
                .or_else(|| self.session_dirs.get(&session_id).cloned());
            self.pending_create_dir = None;
            if let Some(dir) = &working_dir
                && !session_id.is_empty()
            {
                self.session_dirs
                    .entry(session_id.clone())
                    .or_insert_with(|| dir.clone());
            }
            let mut frames = vec![ServerFrame::reply(
                api_id,
                ApiEvent::Attached {
                    session: SessionInfo {
                        user_connected: self.user_connected_sessions.contains(&session_id),
                        edit_stats: None,
                        parent_session_id: None,
                        agent_label: None,
                        swarm_status: None,
                        transcript_bytes: Self::transcript_bytes(&session_id),
                        saved: metadata.as_ref().is_some_and(|value| value.saved),
                        updated_at_ms: metadata
                            .as_ref()
                            .and_then(|value| value.updated_at_ms)
                            .or_else(|| {
                                Self::session_modified_ms(&session_id).map(|value| value as i64)
                            }),
                        last_active_at_ms: metadata
                            .as_ref()
                            .and_then(|value| value.last_active_at_ms),
                        session_id: session_id.clone(),
                        working_dir,
                        title: metadata
                            .as_ref()
                            .and_then(PersistedSessionMetadata::display_title),
                        status: if event["is_processing"].as_bool().unwrap_or(false) {
                            "processing".into()
                        } else {
                            "idle".into()
                        },
                        archived: false,
                        archived_at_ms: None,
                        save_label: metadata
                            .as_ref()
                            .and_then(PersistedSessionMetadata::save_label),
                    },
                },
            )];
            if let Some(frame) = self.pending_mcp_ready.remove(&session_id) {
                frames.push(frame);
            }
            self.pending_mcp_ready.clear();
            if let Some(snapshot) = event.get("side_panel") {
                frames.extend(Self::side_panel_frame(&session_id, snapshot));
            }
            if let Some(snapshot) = event.get("applets") {
                frames.extend(Self::applet_frame(&session_id, snapshot));
            }
            if fresh_activity {
                frames.push(ServerFrame::event(ApiEvent::SessionStatus {
                    session_id,
                    status: if self.observed_turn_active {
                        "running"
                    } else {
                        "idle"
                    }
                    .into(),
                    pending_soft_interrupts: event["pending_soft_interrupts"]
                        .as_u64()
                        .map(|count| count as u32),
                }));
            }
            frames
        } else {
            vec![]
        }
    }

    pub(super) fn mcp_ready_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let Some(sid) = event["session_id"].as_str() else {
            return vec![];
        };
        let Ok(ready) = serde_json::from_value::<ApiEvent>(json!({
            "ev": "mcp_ready", "session_id": sid,
            "tool_count": event["tool_count"], "failed_servers": event["failed_servers"]
        })) else {
            return vec![];
        };
        let frame = ServerFrame::event(ready);
        if self.pending_attach_id.is_some() {
            self.pending_mcp_ready.insert(sid.to_string(), frame);
            vec![]
        } else {
            // A completion queued on this connection before an attachment switch
            // retains its original session ID for SDK event routing.
            vec![frame]
        }
    }

    pub(super) fn split_response_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let Some((_, api_id)) = self
            .pending_fork_id
            .take()
            .filter(|(legacy_id, _)| *legacy_id == id)
        else {
            return vec![];
        };
        let session_id = event["new_session_id"].as_str().unwrap_or("").to_string();
        let metadata = Self::resolve_session_metadata(&session_id);
        vec![ServerFrame::reply(
            api_id,
            ApiEvent::SessionForked {
                session: SessionInfo {
                    user_connected: self.user_connected_sessions.contains(&session_id),
                    edit_stats: None,
                    parent_session_id: None,
                    agent_label: None,
                    swarm_status: None,
                    transcript_bytes: Self::transcript_bytes(&session_id),
                    saved: metadata.as_ref().is_some_and(|value| value.saved),
                    updated_at_ms: Self::session_modified_ms(&session_id).map(|value| value as i64),
                    last_active_at_ms: metadata.as_ref().and_then(|value| value.last_active_at_ms),
                    session_id,
                    working_dir: metadata
                        .as_ref()
                        .and_then(|value| value.working_dir.clone()),
                    title: event["new_session_name"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| {
                            metadata
                                .as_ref()
                                .and_then(PersistedSessionMetadata::display_title)
                        }),
                    status: "idle".into(),
                    archived: false,
                    archived_at_ms: None,
                    save_label: metadata
                        .as_ref()
                        .and_then(PersistedSessionMetadata::save_label),
                },
            },
        )]
    }
}
