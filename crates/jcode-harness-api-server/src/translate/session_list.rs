// Purpose: Merge indexed, persisted and connected sessions and answer stored transcript previews.
// Invariants: Connected sessions survive recency limits and retention. Previews include only user and assistant text.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/metadata.rs
// ├── crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/requests.rs

use super::*;

/// Flatten bare-string or typed-block content, ignoring non-text blocks.
fn flatten_content(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    let Some(blocks) = content.as_array() else {
        return String::new();
    };
    blocks
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
}

impl BridgeState {
    pub(super) fn list_sessions(&mut self, api_id: u64, request: &Value) -> Vec<Outbound> {
        let list_started = std::time::Instant::now();
        // A fresh API connection has not received a daemon `state`
        // snapshot. Start with every persisted record, then merge the
        // live snapshot so unattached dashboards and global event
        // subscribers discover complete session state.
        let limit = request["limit"].as_u64().map(|limit| limit as usize);
        let mut ids: BTreeSet<String> = Self::stored_session_ids(limit).into_iter().collect();
        if limit.is_some() {
            // Bookmarks are how users find old work, so a recency
            // limit must never hide them from pickers.
            ids.extend(Self::saved_session_ids());
        }
        let ids_loaded = list_started.elapsed();
        ids.extend(self.known_sessions.iter().cloned());
        if let Some(attached) = self.session_id.clone() {
            ids.insert(attached);
        }
        if let Some(limit) = limit {
            let mut recent: Vec<_> = ids.into_iter().collect();
            recent.sort_unstable_by_key(|id| std::cmp::Reverse(Self::session_modified_ms(id)));
            recent.truncate(limit);
            ids = recent.into_iter().collect();
        }
        // Connected user clients must remain discoverable even when
        // their idle session is older than the persisted recency page.
        ids.extend(self.user_connected_sessions.iter().cloned());
        // Titles are deliberately not cached. A rename is persisted
        // before `SessionRenamed` is broadcast, and every list call
        // should reflect that newest canonical value even on another
        // API connection.
        let indexed_metadata: BTreeMap<_, _> = Self::recent_session_index_entries()
            .into_iter()
            .map(|entry| (entry.session_id.clone(), entry))
            .collect();
        let metadata: BTreeMap<String, PersistedSessionMetadata> = ids
            .iter()
            .filter_map(|id| {
                indexed_metadata
                    .get(id)
                    .map(|entry| {
                        let mut metadata = PersistedSessionMetadata::from(entry);
                        // Rows indexed before labels were tracked have
                        // no label. Only saved sessions can carry one,
                        // so the record read stays rare.
                        if metadata.saved && metadata.save_label.is_none() {
                            metadata.save_label = Self::resolve_session_metadata(id)
                                .and_then(|record| record.save_label);
                        }
                        metadata
                    })
                    .or_else(|| Self::resolve_session_metadata(id))
                    .map(|metadata| (id.clone(), metadata))
            })
            .collect();
        let mut metadata = metadata;
        Self::backfill_prompt_titles(&ids, &indexed_metadata, &mut metadata);
        let metadata_loaded = list_started.elapsed();
        for id in &ids {
            if !self.session_dirs.contains_key(id)
                && let Some(dir) = metadata
                    .get(id)
                    .and_then(|metadata| metadata.working_dir.clone())
            {
                self.session_dirs.insert(id.clone(), dir);
            }
        }
        let _write_guard = Self::state_write_guard();
        let mut archive = Self::load_archive_state();
        if let Some(days) = archive.archive_after_days {
            let cutoff = Self::now_ms().saturating_sub(u64::from(days) * 86_400_000);
            let mut changed = false;
            for id in &ids {
                if self.session_id.as_ref() == Some(id)
                    || self.user_connected_sessions.contains(id)
                    || archive.sessions.contains_key(id)
                {
                    continue;
                }
                if Self::session_modified_ms(id).is_some_and(|modified| modified < cutoff) {
                    archive.sessions.insert(id.clone(), Self::now_ms());
                    changed = true;
                }
            }
            if changed && let Err(message) = Self::save_archive_state(&archive) {
                return Self::error_reply(api_id, ErrorCode::Internal, &message);
            }
        }
        let include_archived = request["include_archived"].as_bool().unwrap_or(false);
        let mut sessions: Vec<_> = ids
            .into_iter()
            .filter(|session_id| include_archived || !archive.sessions.contains_key(session_id))
            .map(|session_id| SessionInfo {
                user_connected: self.user_connected_sessions.contains(&session_id),
                edit_stats: None,
                parent_session_id: None,
                agent_label: None,
                swarm_status: None,
                working_dir: self
                    .session_dirs
                    .get(&session_id)
                    .or_else(|| self.user_connected_session_dirs.get(&session_id))
                    .cloned(),
                title: metadata
                    .get(&session_id)
                    .and_then(PersistedSessionMetadata::display_title),
                status: if self.session_id.as_ref() == Some(&session_id) {
                    "attached".into()
                } else {
                    "idle".into()
                },
                transcript_bytes: Self::transcript_bytes(&session_id),
                saved: metadata.get(&session_id).is_some_and(|value| value.saved),
                save_label: metadata
                    .get(&session_id)
                    .and_then(PersistedSessionMetadata::save_label),
                updated_at_ms: metadata
                    .get(&session_id)
                    .and_then(|value| value.updated_at_ms)
                    .or_else(|| Self::session_modified_ms(&session_id).map(|value| value as i64)),
                last_active_at_ms: metadata
                    .get(&session_id)
                    .and_then(|value| value.last_active_at_ms),
                archived: archive.sessions.contains_key(&session_id),
                archived_at_ms: archive.sessions.get(&session_id).copied(),
                session_id,
            })
            .collect();
        jcode_harness_api::enrich_sessions_from_local_swarm_state(&mut sessions);
        jcode_harness_api::enrich_sessions_from_local_edit_stats(&mut sessions);
        let completed = list_started.elapsed();
        eprintln!(
            "harness API bridge: list_sessions ids={:.1}ms metadata={:.1}ms total={:.1}ms count={}",
            ids_loaded.as_secs_f64() * 1_000.0,
            metadata_loaded.as_secs_f64() * 1_000.0,
            completed.as_secs_f64() * 1_000.0,
            sessions.len()
        );
        vec![Outbound::Reply(ServerFrame::reply(
            api_id,
            ApiEvent::Sessions { sessions },
        ))]
    }

    /// The last `limit` messages of a session, read from its stored record.
    ///
    /// Content blocks are flattened to their text, which is what a preview
    /// wants: a reader glancing at another session needs the words, not the
    /// tool-call structure around them.
    pub(super) fn stored_tail(session_id: &str, limit: usize) -> Vec<HistoryMessage> {
        let Some(path) = Self::session_record_path(session_id) else {
            return vec![];
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return vec![];
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return vec![];
        };
        let Some(messages) = value["messages"].as_array() else {
            return vec![];
        };
        messages
            .iter()
            .rev()
            .filter_map(|message| {
                let role = message["role"].as_str()?;
                // Only the conversation: a preview of tool traffic would be
                // noise where the point is to recognise which conversation
                // this is.
                if role != "user" && role != "assistant" {
                    return None;
                }
                let content = flatten_content(&message["content"]);
                (!content.trim().is_empty()).then(|| HistoryMessage {
                    response_stats: None,
                    role: role.to_string(),
                    content,
                    tool: None,
                })
            })
            .take(limit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }
}
