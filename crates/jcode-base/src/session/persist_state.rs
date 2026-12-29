// Purpose: Build and apply metadata and track which canonical vectors need appending or rewriting.
// Invariants: Full invalidation dominates appends. Preserve stripped transcript state across resets and honor legacy route presence.
// Outbound module/file tree:
// crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/profile.rs
// └── crates/jcode-base/src/session/record.rs
// Inbound consuming file tree:
// crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// └── crates/jcode-base/src/session_tests/shared_compaction.rs
use super::*;

impl Session {
    pub(super) fn journal_meta(&self) -> SessionJournalMeta {
        SessionJournalMeta {
            parent_id: self.parent_id.clone(),
            title: self.title.clone(),
            custom_title: self.custom_title.clone(),
            system_prompt: self.system_prompt.clone(),
            agent_profile: self.agent_profile.clone(),
            tool_restriction: self.tool_restriction.clone(),
            tool_allowlist: self.tool_allowlist.clone(),
            updated_at: self.updated_at,
            compaction: self.compaction.clone(),
            compaction_unchanged: false,
            provider_session_id: self.provider_session_id.clone(),
            model_usage_turn_id: self.model_usage_turn_id.clone(),
            omitted_response_after: self.omitted_response_after.clone(),
            provider_key: self.provider_key.clone(),
            route_api_method: self.route_api_method.clone(),
            gateway_binding: self.gateway_binding.clone(),
            route_api_method_present: true,
            allow_account_failover: self.allow_account_failover,
            allow_model_fallback: self.allow_model_fallback,
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            account_pins: self.account_pins.clone(),
            account_failover: self.account_failover,
            account_failover_home: self.account_failover_home.clone(),
            context_cap: self.context_cap,
            planning_mode: self.planning_mode,
            subagent_model: self.subagent_model.clone(),
            agent_model_overrides: self.agent_model_overrides.clone(),
            improve_mode: self.improve_mode,
            autoreview_enabled: self.autoreview_enabled,
            autojudge_enabled: self.autojudge_enabled,
            is_canary: self.is_canary,
            testing_build: self.testing_build.clone(),
            runtime: self.runtime.clone(),
            working_dir: self.working_dir.clone(),
            original_working_dir: self.original_working_dir.clone(),
            short_name: self.short_name.clone(),
            status: self.status.clone(),
            last_pid: self.last_pid,
            last_active_at: self.last_active_at,
            is_debug: self.is_debug,
            saved: self.saved,
            save_label: self.save_label.clone(),
        }
    }

    pub fn has_serverless_route(&self) -> bool {
        self.provider_key.as_deref() == Some("serverless")
            || self
                .runtime
                .as_deref()
                .is_some_and(|runtime| runtime.to_ascii_lowercase().contains("serverless"))
    }

    /// An idle relay can outlive its window. A later checkpoint or journal
    /// append belongs to another writer, not to this copy's shutdown path.
    pub fn relay_storage_changed(&self) -> bool {
        self.persist_state
            .relay_version
            .is_some_and(|saved| prewarm::fingerprint(&self.id) != Some(saved))
    }

    pub fn persisted_execution_copy(&self) -> bool {
        self.persist_state.snapshot_exists && self.needs_execution_lock()
    }

    /// Track the exact on-disk generation for execution copies. Metadata
    /// editors and importers may deliberately replace files before saving.
    pub fn needs_execution_lock(&self) -> bool {
        !self.externally_stored && !self.has_serverless_route()
    }

    pub fn fence_execution_copy(&mut self) {
        if !self.externally_stored && self.persist_state.relay_version.is_none() {
            self.persist_state.relay_version = prewarm::fingerprint(&self.id);
        }
    }

    pub(super) fn reset_persist_state(&mut self, snapshot_exists: bool) {
        self.persist_state = SessionPersistState {
            snapshot_exists,
            relay_version: if snapshot_exists
                && !self.externally_stored
                && (self.has_serverless_route() || self.persist_state.relay_version.is_some())
            {
                prewarm::fingerprint(&self.id)
            } else {
                None
            },
            messages_len: self.messages.len(),
            env_snapshots_len: self.env_snapshots.len(),
            memory_injections_len: self.memory_injections.len(),
            replay_events_len: self.replay_events.len(),
            messages_mode: PersistVectorMode::Clean,
            env_snapshots_mode: PersistVectorMode::Clean,
            memory_injections_mode: PersistVectorMode::Clean,
            replay_events_mode: PersistVectorMode::Clean,
            last_meta: Some(self.journal_meta()),
            transcript_stripped: self.persist_state.transcript_stripped,
        };
    }

    pub(super) fn mark_messages_append_dirty(&mut self) {
        if self.persist_state.messages_mode != PersistVectorMode::Full {
            self.persist_state.messages_mode = PersistVectorMode::Append;
        }
        if self.provider_messages_cache_mode != PersistVectorMode::Full {
            self.provider_messages_cache_mode = PersistVectorMode::Append;
        }
    }

    pub(super) fn mark_messages_full_dirty(&mut self) {
        self.persist_state.messages_mode = PersistVectorMode::Full;
        self.provider_messages_cache_mode = PersistVectorMode::Full;
    }

    pub(super) fn mark_env_snapshots_append_dirty(&mut self) {
        if self.persist_state.env_snapshots_mode != PersistVectorMode::Full {
            self.persist_state.env_snapshots_mode = PersistVectorMode::Append;
        }
    }

    pub(super) fn mark_memory_injections_append_dirty(&mut self) {
        if self.persist_state.memory_injections_mode != PersistVectorMode::Full {
            self.persist_state.memory_injections_mode = PersistVectorMode::Append;
        }
    }

    pub(super) fn mark_replay_events_append_dirty(&mut self) {
        if self.persist_state.replay_events_mode != PersistVectorMode::Full {
            self.persist_state.replay_events_mode = PersistVectorMode::Append;
        }
    }

    pub(super) fn apply_journal_meta(&mut self, meta: SessionJournalMeta) {
        self.parent_id = meta.parent_id;
        self.title = meta.title;
        self.custom_title = meta.custom_title;
        self.system_prompt = meta.system_prompt;
        self.agent_profile = meta.agent_profile;
        self.tool_restriction = meta.tool_restriction;
        self.tool_allowlist = meta.tool_allowlist;
        self.updated_at = meta.updated_at;
        if !meta.compaction_unchanged {
            self.compaction = meta.compaction;
        }
        self.provider_session_id = meta.provider_session_id;
        self.model_usage_turn_id = meta.model_usage_turn_id;
        // An older writer's metadata must not clear known coverage gaps.
        self.omitted_response_after
            .extend(meta.omitted_response_after);
        self.provider_key = meta.provider_key;
        if meta.route_api_method_present {
            self.route_api_method = meta.route_api_method;
            self.gateway_binding = meta.gateway_binding;
            self.allow_account_failover = meta.allow_account_failover;
            self.allow_model_fallback = meta.allow_model_fallback;
        }
        self.model = meta.model;
        self.reasoning_effort = meta.reasoning_effort;
        self.account_pins = meta.account_pins;
        self.account_failover = meta.account_failover;
        self.account_failover_home = meta.account_failover_home;
        self.context_cap = meta.context_cap;
        self.planning_mode = meta.planning_mode;
        self.subagent_model = meta.subagent_model;
        self.agent_model_overrides = meta.agent_model_overrides;
        self.improve_mode = meta.improve_mode;
        self.autoreview_enabled = meta.autoreview_enabled;
        self.autojudge_enabled = meta.autojudge_enabled;
        self.is_canary = meta.is_canary;
        self.testing_build = meta.testing_build;
        self.runtime = meta.runtime;
        self.working_dir = meta.working_dir;
        self.original_working_dir = meta.original_working_dir;
        self.short_name = meta.short_name;
        self.status = meta.status;
        self.last_pid = meta.last_pid;
        self.last_active_at = meta.last_active_at;
        self.is_debug = meta.is_debug;
        self.saved = meta.saved;
        self.save_label = meta.save_label;
        self.mark_memory_profile_dirty();
    }
}
