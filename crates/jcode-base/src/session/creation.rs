// Purpose: Construct fresh sessions and hydrate metadata-only and remote startup records.
// Invariants: Respect test and serverless settings, avoid active names and flag transcript-less startup copies before saving.
// Outbound module/file tree:
// crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/model.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests/access.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/bounded_wire_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/recent_session_index/resume_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/clone_policy_tests.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/metadata_tests.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/render/final_text_tests.rs
// ├── crates/jcode-base/src/session/render/image_context_tests.rs
// ├── crates/jcode-base/src/session/render/prompt_count_tests.rs
// ├── crates/jcode-base/src/session/render/response_stats.rs
// ├── crates/jcode-base/src/session/transcript.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-base/src/session_tests/cases/history_window.rs
// ├── crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/rewind.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/session_tests/cases/startup.rs
// ├── crates/jcode-base/src/session_tests/cases_additional_tests.rs
// ├── crates/jcode-base/src/session_tests/compaction_elision.rs
// ├── crates/jcode-base/src/session_tests/export_redaction.rs
// ├── crates/jcode-base/src/session_tests/export_sharing.rs
// ├── crates/jcode-base/src/session_tests/memory_profile_tests.rs
// ├── crates/jcode-base/src/session_tests/provider_identity_tests.rs
// ├── crates/jcode-base/src/session_tests/reasoning_render_tests.rs
// ├── crates/jcode-base/src/session_tests/shared_compaction.rs
// ├── crates/jcode-base/src/session_tests/shared_payload.rs
// ├── crates/jcode-base/src/session_tests/tool_image_decay.rs
// ├── crates/jcode-base/src/sidecar_part_02_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/projection_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_telemetry_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct SessionStartupStub {
    id: String,
    #[serde(default)]
    created_from_phone: bool,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    custom_title: Option<String>,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    agent_profile: Option<crate::agent_profile::AgentProfile>,
    #[serde(default)]
    tool_restriction: Option<crate::agent_profile::ToolNarrowing>,
    tool_allowlist: Option<Vec<String>>,
    #[serde(default)]
    omitted_response_after: BTreeSet<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    #[serde(default)]
    compaction: Option<std::sync::Arc<StoredCompactionState>>,
    #[serde(default)]
    provider_session_id: Option<String>,
    #[serde(default)]
    provider_key: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    route_api_method: Option<String>,
    #[serde(default)]
    gateway_binding: Option<String>,
    #[serde(default)]
    allow_account_failover: bool,
    #[serde(default)]
    allow_model_fallback: bool,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    account_pins: BTreeMap<String, AccountPin>,
    #[serde(default)]
    account_failover: Option<bool>,
    #[serde(default)]
    account_failover_home: BTreeMap<String, AccountPin>,
    context_cap: Option<usize>,
    #[serde(default)]
    planning_mode: bool,
    #[serde(default)]
    subagent_model: Option<String>,
    #[serde(default)]
    agent_model_overrides: AgentModelOverrides,
    #[serde(default)]
    improve_mode: Option<SessionImproveMode>,
    #[serde(default)]
    autoreview_enabled: Option<bool>,
    #[serde(default)]
    autojudge_enabled: Option<bool>,
    #[serde(default)]
    is_canary: bool,
    #[serde(default)]
    testing_build: Option<String>,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    working_dir: Option<String>,
    #[serde(default)]
    original_working_dir: Option<String>,
    #[serde(default)]
    short_name: Option<String>,
    #[serde(default)]
    status: SessionStatus,
    #[serde(default)]
    last_pid: Option<u32>,
    #[serde(default)]
    last_active_at: Option<DateTime<Utc>>,
    #[serde(default)]
    is_debug: bool,
    #[serde(default)]
    saved: bool,
    #[serde(default)]
    save_label: Option<String>,
    #[serde(default)]
    migration_epoch: u64,
}

pub(super) fn current_working_dir_string() -> Option<String> {
    std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

fn env_flag_enabled(name: &str) -> bool {
    jcode_env::var(name)
        .map(|v| {
            let trimmed = v.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn default_is_test_session() -> bool {
    env_flag_enabled("JCODE_TEST_SESSION")
}

/// Runtime label for new sessions, from the environment `--serverless` sets.
fn current_runtime_label() -> Option<String> {
    let value = match jcode_env::var("JCODE_SERVERLESS_RUNTIME") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return None,
        Err(std::env::VarError::NotUnicode(_)) => {
            crate::logging::debug("Ignoring non-Unicode JCODE_SERVERLESS_RUNTIME label");
            return None;
        }
    };
    let value = value.trim();
    (!value.is_empty()).then(|| {
        if value.to_ascii_lowercase().contains("serverless") {
            value.to_string()
        } else {
            format!("serverless · {value}")
        }
    })
}

impl Session {
    pub(super) fn session_from_startup_stub(stub: SessionStartupStub) -> Self {
        let mut session = Self::create_with_id(stub.id, stub.parent_id, stub.title);
        session.created_from_phone = stub.created_from_phone;
        session.custom_title = stub.custom_title;
        session.system_prompt = stub.system_prompt;
        session.agent_profile = stub.agent_profile;
        session.tool_restriction = stub.tool_restriction;
        session.tool_allowlist = stub.tool_allowlist;
        session.omitted_response_after = stub.omitted_response_after;
        session.created_at = stub.created_at;
        session.updated_at = stub.updated_at;
        session.compaction = stub.compaction;
        session.provider_session_id = stub.provider_session_id;
        session.provider_key = stub.provider_key;
        session.model = stub.model;
        session.route_api_method = stub.route_api_method;
        session.gateway_binding = stub.gateway_binding;
        session.allow_account_failover = stub.allow_account_failover;
        session.allow_model_fallback = stub.allow_model_fallback;
        session.reasoning_effort = stub.reasoning_effort;
        session.account_pins = stub.account_pins;
        session.account_failover = stub.account_failover;
        session.account_failover_home = stub.account_failover_home;
        session.context_cap = stub.context_cap;
        session.planning_mode = stub.planning_mode;
        session.subagent_model = stub.subagent_model;
        session.agent_model_overrides = stub.agent_model_overrides;
        session.improve_mode = stub.improve_mode;
        session.autoreview_enabled = stub.autoreview_enabled;
        session.autojudge_enabled = stub.autojudge_enabled;
        session.is_canary = stub.is_canary;
        session.testing_build = stub.testing_build;
        session.runtime = stub.runtime;
        session.working_dir = stub.working_dir;
        session.original_working_dir = stub.original_working_dir;
        session.short_name = stub.short_name;
        session.status = stub.status;
        session.last_pid = stub.last_pid;
        session.last_active_at = stub.last_active_at;
        session.is_debug = stub.is_debug;
        session.saved = stub.saved;
        session.save_label = stub.save_label;
        session.migration_epoch = stub.migration_epoch;
        session.messages.clear();
        session.env_snapshots.clear();
        session.memory_injections.clear();
        session.replay_events.clear();
        session.rebuild_memory_profile_cache();
        session.reset_persist_state(true);
        session.persist_state.transcript_stripped = true;
        session
    }

    pub(super) fn session_from_remote_startup_snapshot(
        snapshot: RemoteStartupSessionSnapshot,
    ) -> Self {
        let mut session = Self::create_with_id(snapshot.id, snapshot.parent_id, snapshot.title);
        session.created_from_phone = snapshot.created_from_phone;
        session.custom_title = snapshot.custom_title;
        session.system_prompt = snapshot.system_prompt;
        session.agent_profile = snapshot.agent_profile;
        session.tool_restriction = snapshot.tool_restriction;
        session.tool_allowlist = snapshot.tool_allowlist;
        session.omitted_response_after = snapshot.omitted_response_after;
        session.created_at = snapshot.created_at;
        session.updated_at = snapshot.updated_at;
        session.messages = snapshot.messages;
        session.compaction = snapshot.compaction;
        session.provider_session_id = snapshot.provider_session_id;
        session.provider_key = snapshot.provider_key;
        session.model = snapshot.model;
        session.route_api_method = snapshot.route_api_method;
        session.allow_account_failover = snapshot.allow_account_failover;
        session.allow_model_fallback = snapshot.allow_model_fallback;
        session.reasoning_effort = snapshot.reasoning_effort;
        session.account_pins = snapshot.account_pins;
        session.account_failover = snapshot.account_failover;
        session.account_failover_home = snapshot.account_failover_home;
        session.context_cap = snapshot.context_cap;
        session.planning_mode = snapshot.planning_mode;
        session.subagent_model = snapshot.subagent_model;
        session.agent_model_overrides = snapshot.agent_model_overrides;
        session.improve_mode = snapshot.improve_mode;
        session.autoreview_enabled = snapshot.autoreview_enabled;
        session.autojudge_enabled = snapshot.autojudge_enabled;
        session.is_canary = snapshot.is_canary;
        session.testing_build = snapshot.testing_build;
        session.runtime = snapshot.runtime;
        session.working_dir = snapshot.working_dir;
        session.original_working_dir = snapshot.original_working_dir;
        session.short_name = snapshot.short_name;
        session.status = snapshot.status;
        session.last_pid = snapshot.last_pid;
        session.last_active_at = snapshot.last_active_at;
        session.is_debug = snapshot.is_debug;
        session.saved = snapshot.saved;
        session.save_label = snapshot.save_label;
        session.replay_events.clear();
        session.env_snapshots.clear();
        session.memory_injections.clear();
        session.mark_memory_profile_dirty();
        session.reset_persist_state(true);
        session.reset_provider_messages_cache();
        session
    }

    pub fn create_with_id(
        session_id: String,
        parent_id: Option<String>,
        title: Option<String>,
    ) -> Self {
        let short_name = extract_session_name(&session_id).map(|s| s.to_string());
        Self::create_named(session_id, parent_id, title, short_name)
    }

    fn create_named(
        session_id: String,
        parent_id: Option<String>,
        title: Option<String>,
        short_name: Option<String>,
    ) -> Self {
        let now = Utc::now();
        let is_debug = default_is_test_session();
        let mut session = Self {
            id: session_id,
            created_from_phone: false,
            parent_id,
            title,
            custom_title: None,
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
            retained_through: None,
            system_prompt: None,
            agent_profile: None,
            tool_restriction: None,
            tool_allowlist: None,
            model_usage_turn_id: None,
            omitted_response_after: BTreeSet::new(),
            compaction: None,
            provider_session_id: None,
            provider_key: None,
            model: None,
            route_api_method: None,
            gateway_binding: None,
            allow_account_failover: false,
            allow_model_fallback: false,
            reasoning_effort: None,
            account_pins: BTreeMap::new(),
            account_failover: None,
            account_failover_home: BTreeMap::new(),
            context_cap: None,
            planning_mode: false,
            subagent_model: None,
            agent_model_overrides: AgentModelOverrides::new(),
            improve_mode: None,
            autoreview_enabled: None,
            autojudge_enabled: None,
            is_canary: false,
            testing_build: None,
            runtime: current_runtime_label(),
            working_dir: current_working_dir_string(),
            original_working_dir: None,
            short_name,
            status: SessionStatus::Active,
            last_pid: Some(std::process::id()),
            last_active_at: Some(now),
            is_debug,
            saved: false,
            save_label: None,
            env_snapshots: Vec::new(),
            memory_injections: Vec::new(),
            replay_events: Vec::new(),
            migration_epoch: 0,
            persist_state: SessionPersistState::default(),
            externally_stored: false,
            provider_messages_cache: Vec::new(),
            provider_message_prefix_hashes_cache: Vec::new(),
            provider_messages_cache_len: 0,
            provider_messages_cache_mode: PersistVectorMode::Full,
            memory_profile_cache: SessionMemoryProfileCache::default(),
            memory_profile_dirty: false,
        };
        session.reset_persist_state(false);
        session
    }

    pub fn create(parent_id: Option<String>, title: Option<String>) -> Self {
        // Keep memorable identities distinct across all currently active
        // sessions. This naturally covers swarm members and survives a server
        // reload because active PID markers retain their encoded short names.
        let used_names = active_session_ids()
            .into_iter()
            .filter_map(|session_id| extract_session_name(&session_id).map(str::to_string))
            .collect::<HashSet<_>>();
        let (id, short_name) = new_memorable_session_id_avoiding(&used_names);
        Self::create_named(id, parent_id, title, Some(short_name))
    }

    /// The authenticated gateway owns snapshots and lifecycle, including after
    /// restoring a continuation. Do not write a second host-local transcript.
    pub fn use_external_store(&mut self) {
        self.externally_stored = true;
        self.working_dir = None;
        self.original_working_dir = None;
    }
}
