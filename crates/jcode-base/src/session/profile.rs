// Purpose: Build detailed and cached session memory reports from canonical and provider histories.
// Invariants: Deduplicate shared capacities and recompute dirty measurements before returning cached snapshots.
// Outbound module/file tree:
// crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session_tests/cases_additional_tests.rs
// └── crates/jcode-base/src/session_tests/memory_profile_tests.rs
use super::*;

impl Session {
    pub fn debug_memory_profile(&self) -> serde_json::Value {
        let message_stats =
            summarize_message_content(self.messages.iter().map(|message| &*message.content));

        let session_message_json_bytes: usize =
            self.messages.iter().map(stored_message_json_bytes).sum();
        let provider_cache_stats = summarize_message_content(
            self.provider_messages_cache
                .iter()
                .map(|message| &*message.content),
        );
        let provider_messages_cache_json_bytes: usize = self
            .provider_messages_cache
            .iter()
            .map(Message::serialized_json_bytes)
            .sum();
        let provider_cache_shared_content_count = self
            .provider_messages_cache
            .iter()
            .zip(&self.messages)
            .filter(|(cached, source)| cached.content.shares_storage_with(&source.content))
            .count();
        let env_snapshots_json_bytes: usize =
            self.env_snapshots.iter().map(estimate_json_bytes).sum();
        let memory_injections_json_bytes: usize =
            self.memory_injections.iter().map(estimate_json_bytes).sum();
        let replay_events_json_bytes: usize =
            self.replay_events.iter().map(estimate_json_bytes).sum();
        let compaction_json_bytes = self
            .memory_profile_cache
            .compaction_json_bytes
            .bytes(self.compaction.as_ref());
        let compaction_summary_bytes = self
            .compaction
            .as_ref()
            .map(|c| c.summary_text.len())
            .unwrap_or(0);
        let compaction_encrypted_bytes = self
            .compaction
            .as_ref()
            .and_then(|c| c.openai_encrypted_content.as_ref())
            .map(|text| text.len())
            .unwrap_or(0);
        let metadata_payload_capacity = self
            .persist_state
            .last_meta
            .as_ref()
            .and_then(|meta| meta.compaction.as_ref())
            .filter(|stored| {
                !self
                    .compaction
                    .as_ref()
                    .is_some_and(|canonical| std::sync::Arc::ptr_eq(canonical, stored))
            })
            .map(|stored| {
                let encrypted_bytes = stored
                    .openai_encrypted_content
                    .as_ref()
                    .filter(|body| {
                        !self
                            .compaction
                            .as_ref()
                            .and_then(|canonical| canonical.openai_encrypted_content.as_ref())
                            .is_some_and(|canonical| std::sync::Arc::ptr_eq(canonical, body))
                    })
                    .map_or(0, |body| body.len());
                stored.summary_text.capacity() + encrypted_bytes
            })
            .unwrap_or(0);

        // Diagnostic-only traversal of both retained roots. One accounting pass
        // avoids charging shared canonical/provider payload allocations twice.
        let mut capacity = jcode_message_types::content_capacity::ContentCapacityAccounting::new();
        capacity.record_vec_allocation(&self.messages);
        capacity.record_vec_allocation(&self.provider_messages_cache);
        for message in &self.messages {
            capacity.record_shared(&message.content);
        }
        for message in &self.provider_messages_cache {
            capacity.record_shared(&message.content);
        }
        let capacity = capacity.finish();

        serde_json::json!({
            "session_id": self.id,
            "retained_transcript_capacity": {
                "scope": "canonical messages and provider message cache, shared backing counted once",
                "known_heap_bytes": capacity.known_heap_bytes(),
                "string_len_bytes": capacity.string_len_bytes,
                "string_capacity_bytes": capacity.string_capacity_bytes,
                "vec_capacity_bytes": capacity.vec_capacity_bytes,
                "shared_backings": capacity.shared_backings,
                "shared_references": capacity.shared_references,
                "json_object_entries": capacity.json_object_entries,
                "is_lower_bound": true,
                "excluded_overhead": "JSON map nodes/buckets, Arc headers, allocator metadata/rounding/fragmentation, and non-content message fields",
            },
            "messages": {
                "count": self.messages.len(),
                "json_bytes": session_message_json_bytes,
                "memory": message_stats.to_json(),
            },
            "compaction": {
                "present": self.compaction.is_some(),
                "covers_up_to_turn": self
                    .compaction
                    .as_ref()
                    .map(|c| c.covers_up_to_turn)
                    .unwrap_or(0),
                "original_turn_count": self
                    .compaction
                    .as_ref()
                    .map(|c| c.original_turn_count)
                    .unwrap_or(0),
                "compacted_count": self
                    .compaction
                    .as_ref()
                    .map(|c| c.compacted_count)
                    .unwrap_or(0),
                "json_bytes": compaction_json_bytes,
                "summary_text_bytes": compaction_summary_bytes,
                "retained_payload_capacity_bytes": self.compaction.as_ref().map(|c| {
                    c.summary_text.capacity() + c.openai_encrypted_content.as_ref().map_or(0, |body| body.len())
                }).unwrap_or(0),
                "persisted_metadata_payload_capacity_bytes": metadata_payload_capacity,
                "encrypted_content_bytes": compaction_encrypted_bytes,
            },
            "env_snapshots": {
                "count": self.env_snapshots.len(),
                "json_bytes": env_snapshots_json_bytes,
            },
            "memory_injections": {
                "count": self.memory_injections.len(),
                "json_bytes": memory_injections_json_bytes,
            },
            "replay_events": {
                "count": self.replay_events.len(),
                "json_bytes": replay_events_json_bytes,
            },
            "provider_messages_cache": {
                "count": self.provider_messages_cache.len(),
                "source_len": self.provider_messages_cache_len,
                "mode": persist_vector_mode_label(self.provider_messages_cache_mode),
                "json_bytes": provider_messages_cache_json_bytes,
                "content_shared_with_source_count": provider_cache_shared_content_count,
                "memory": provider_cache_stats.to_json(),
            },
            "totals": {
                "payload_text_bytes": message_stats.payload_text_bytes(),
                "json_bytes": session_message_json_bytes
                    + provider_messages_cache_json_bytes
                    + env_snapshots_json_bytes
                    + memory_injections_json_bytes
                    + replay_events_json_bytes
                    + compaction_json_bytes,
                "canonical_transcript_json_bytes": session_message_json_bytes,
                "provider_cache_json_bytes": provider_messages_cache_json_bytes,
                "canonical_tool_result_bytes": message_stats.tool_result_bytes,
                "provider_cache_tool_result_bytes": provider_cache_stats.tool_result_bytes,
                "canonical_large_blob_bytes": message_stats.large_block_bytes,
                "provider_cache_large_blob_bytes": provider_cache_stats.large_block_bytes,
            }
        })
    }

    pub(super) fn mark_memory_profile_dirty(&mut self) {
        self.memory_profile_dirty = true;
    }

    pub(super) fn rebuild_memory_profile_cache(&mut self) {
        let message_stats =
            summarize_message_content(self.messages.iter().map(|message| &*message.content));
        let provider_cache_stats = summarize_message_content(
            self.provider_messages_cache
                .iter()
                .map(|message| &*message.content),
        );

        self.memory_profile_cache = SessionMemoryProfileCache {
            compaction_json_bytes: self.memory_profile_cache.compaction_json_bytes.clone(),
            messages_count: self.messages.len(),
            messages_json_bytes: self.messages.iter().map(stored_message_json_bytes).sum(),
            message_stats,
            env_snapshots_count: self.env_snapshots.len(),
            env_snapshots_json_bytes: self.env_snapshots.iter().map(estimate_json_bytes).sum(),
            memory_injections_count: self.memory_injections.len(),
            memory_injections_json_bytes: self
                .memory_injections
                .iter()
                .map(estimate_json_bytes)
                .sum(),
            replay_events_count: self.replay_events.len(),
            replay_events_json_bytes: self.replay_events.iter().map(estimate_json_bytes).sum(),
            provider_cache_count: self.provider_messages_cache.len(),
            provider_cache_json_bytes: self
                .provider_messages_cache
                .iter()
                .map(Message::serialized_json_bytes)
                .sum(),
            provider_cache_stats,
        };
        self.memory_profile_dirty = false;
    }

    fn ensure_memory_profile_cache(&mut self) {
        if self.memory_profile_dirty {
            self.rebuild_memory_profile_cache();
        }
    }

    pub fn memory_profile_snapshot(&mut self) -> SessionMemoryProfileSnapshot {
        self.ensure_memory_profile_cache();
        let compaction_json_bytes = self
            .memory_profile_cache
            .compaction_json_bytes
            .bytes(self.compaction.as_ref());

        SessionMemoryProfileSnapshot {
            message_count: self.memory_profile_cache.messages_count,
            provider_cache_message_count: self.memory_profile_cache.provider_cache_count,
            env_snapshot_count: self.memory_profile_cache.env_snapshots_count,
            memory_injection_count: self.memory_profile_cache.memory_injections_count,
            replay_event_count: self.memory_profile_cache.replay_events_count,
            payload_text_bytes: self.memory_profile_cache.message_stats.payload_text_bytes(),
            total_json_bytes: self.memory_profile_cache.messages_json_bytes
                + self.memory_profile_cache.provider_cache_json_bytes
                + self.memory_profile_cache.env_snapshots_json_bytes
                + self.memory_profile_cache.memory_injections_json_bytes
                + self.memory_profile_cache.replay_events_json_bytes
                + compaction_json_bytes,
            provider_cache_json_bytes: self.memory_profile_cache.provider_cache_json_bytes,
            canonical_tool_result_bytes: self.memory_profile_cache.message_stats.tool_result_bytes,
            provider_cache_tool_result_bytes: self
                .memory_profile_cache
                .provider_cache_stats
                .tool_result_bytes,
            canonical_large_blob_bytes: self.memory_profile_cache.message_stats.large_block_bytes,
            provider_cache_large_blob_bytes: self
                .memory_profile_cache
                .provider_cache_stats
                .large_block_bytes,
        }
    }
}
