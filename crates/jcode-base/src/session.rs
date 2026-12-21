// Purpose: Expose the canonical record and register lifecycle, storage, rendering and test modules.
// Invariants: Preserve public session paths and isolate test-only helpers and fixtures from normal builds.
// Outbound module/file tree:
// crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session/account_route.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/clone_policy.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/load_telemetry.rs
// ├── crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/session/maintenance.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/metadata.rs
// ├── crates/jcode-base/src/session/model.rs
// ├── crates/jcode-base/src/session/parallel_messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/ports.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/session/rewind.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session/streaming.rs
// ├── crates/jcode-base/src/session/transcript.rs
// ├── crates/jcode-base/src/session/usage.rs
// ├── crates/jcode-base/src/session/window_closures.rs
// ├── crates/jcode-base/src/session_redaction.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── crates/jcode-base/src/session_tests/shared_compaction.rs
// ├── crates/jcode-base/src/session_tests/shared_payload.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session.rs
// ├── ./crates/jcode-app-core/src/agent/{history_state.rs, lifecycle.rs, status.rs}
// ├── ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs} ./crates/jcode-app-core/src/agent/provider/{settings.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{response.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{response.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{interrupt_delivery.rs, memory_history.rs, prompt_state.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/ambient/prompt/{observations.rs} ./crates/jcode-app-core/src/ambient/{runner_delivery.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_live_delivery_tests.rs, runner_tests.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{payload.rs} ./crates/jcode-app-core/src/server/account_startup/{identity.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_startup.rs, client_lifecycle_subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, session_transfer_snapshot.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_switch.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime.rs} ./crates/jcode-app-core/src/session_commands/{export.rs, lookup.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{metadata.rs, service_tests.rs, services.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{history.rs} ./crates/jcode-app-core/src/tool/{creation_policy_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_lock.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/tests/{builds.rs, reconciliation.rs, session_actions.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{local.rs, results.rs} ./crates/jcode-base/src/agent_profile/{worker.rs}
// ├── ./crates/jcode-base/src/{agent_profile_tools_tests.rs, compaction_transfer.rs, file_history.rs}
// ├── ./crates/jcode-base/src/{file_history_assistant_tests.rs, file_history_conversation.rs, file_history_listing_tests.rs}
// ├── ./crates/jcode-base/src/{file_history_tests.rs, import.rs, import_sqlite_budget_tests.rs, import_tests.rs, lib.rs}
// ├── ./crates/jcode-base/src/{mobile_runner.rs, mobile_sync.rs, mobile_sync_backoff_tests.rs, mobile_sync_helpers_01.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_incremental_cache.rs, mobile_sync_incremental_cache_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_tests_additional_tests.rs, process_title.rs, recent_session_index.rs, safety.rs}
// ├── ./crates/jcode-base/src/{session_redaction.rs, session_telemetry.rs, sidecar_part_02_tests.rs}
// ├── ./crates/jcode-base/src/compaction/{accounting.rs, persistence_tests.rs}
// ├── ./crates/jcode-base/src/file_history/{rewind.rs, transactions.rs}
// ├── ./crates/jcode-base/src/file_history_tests/{recovery.rs, transcript.rs} ./crates/jcode-base/src/import/{claude.rs}
// ├── ./crates/jcode-base/src/import/{claude_tests.rs, history.rs, opencode.rs, sqlite_resume_tests.rs, takeover_tests.rs}
// ├── ./crates/jcode-base/src/import/{transcript_tests.rs, transcripts.rs} ./crates/jcode-base/src/memory/{extraction.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{wire_payload.rs} ./crates/jcode-base/src/mobile_sync_tests/{bounded_wire_tests.rs}
// ├── ./crates/jcode-base/src/mobile_sync_tests/{images.rs, notifications.rs, structured.rs}
// ├── ./crates/jcode-base/src/opencode_db/{wal_tests.rs} ./crates/jcode-base/src/provider/selection/{session.rs}
// ├── ./crates/jcode-base/src/recent_session_index/{resume_tests.rs} ./crates/jcode-base/src/session/{agent_models.rs}
// ├── ./crates/jcode-base/src/session/{clone_policy.rs, clone_policy_tests.rs, crash.rs, creation.rs, initial_context.rs}
// ├── ./crates/jcode-base/src/session/{lifecycle.rs, lookup.rs, memory_profile.rs, messages.rs, metadata.rs}
// ├── ./crates/jcode-base/src/session/{metadata_tests.rs, persist_state.rs, persistence.rs, ports.rs, prewarm.rs, profile.rs}
// ├── ./crates/jcode-base/src/session/{provider_cache.rs, reload_handoff.rs, render.rs, resume_cache.rs, rewind.rs}
// ├── ./crates/jcode-base/src/session/{transcript.rs} ./crates/jcode-base/src/session/crash/batch_crash_tests/{resume.rs}
// ├── ./crates/jcode-base/src/session/crash/{scan.rs} ./crates/jcode-base/src/session/persistence/{load.rs, save.rs}
// ├── ./crates/jcode-base/src/session/ports/{tests.rs} ./crates/jcode-base/src/session/render/{final_text_original.rs}
// ├── ./crates/jcode-base/src/session/render/{final_text_tests.rs, history.rs, image_context_original.rs}
// ├── ./crates/jcode-base/src/session/render/{image_context_tests.rs, prompt_count_tests.rs, response_stats.rs, tools.rs}
// ├── ./crates/jcode-base/src/session/render/{user_input.rs} ./crates/jcode-base/src/session_tests/{cases.rs}
// ├── ./crates/jcode-base/src/session_tests/{cases_additional_tests.rs, compaction_elision.rs, export_redaction.rs}
// ├── ./crates/jcode-base/src/session_tests/{export_sharing.rs, memory_profile_tests.rs, provider_identity_tests.rs}
// ├── ./crates/jcode-base/src/session_tests/{reasoning_render_tests.rs, shared_compaction.rs, shared_payload.rs}
// ├── ./crates/jcode-base/src/session_tests/{tool_image_decay.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{display_roles.rs, history_window.rs, images.rs, journal_compaction.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{journal_metadata.rs, journal_recovery.rs, metadata.rs, rewind.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{snapshots.rs, startup.rs} ./crates/jcode-base/src/sidecar/{client.rs}
// ├── ./crates/jcode-base/tests/{claude_import_integration.rs} ./crates/jcode-tui/src/tui/{app.rs, memory_profile.rs}
// ├── ./crates/jcode-tui/src/tui/{mod_helpers_01.rs, render_state.rs, session_picker.rs, workspace_client.rs}
// ├── ./crates/jcode-tui/src/tui/app/{catchup.rs, input_helpers_01.rs, pending_actions.rs, replay_export.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay_export_tests.rs, replay_live.rs, retained_contract_tests.rs, runtime_types.rs}
// ├── ./crates/jcode-tui/src/tui/app/{session_fields.rs, state_ui_maintenance_merge.rs, state_ui_messages_overnight.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_history.rs, tui_lifecycle_initial_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_remote_startup.rs, tui_lifecycle_runtime.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_session.rs, tui_lifecycle_startup.rs, tui_state_panel.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_fields.rs} ./crates/jcode-tui/src/tui/app/commands/{metadata.rs, navigation.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{session.rs} ./crates/jcode-tui/src/tui/app/commands_improve/{prompts.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs, prompts.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs} ./crates/jcode-tui/src/tui/app/debug_profile/{owned.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{agent_models.rs, session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{reasoning_region.rs, session_save.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/local/{background.rs, events.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{session_persistence.rs} ./crates/jcode-tui/src/tui/app/replay/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{clear_runtime_state.rs, command_suggestions_cache.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{image_placeholder_commands.rs, local_account_route_pins.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{long_transcript_scroll_perf.rs, recent_history.rs, remote_feedback_roles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_recovery.rs, ssh_remote.rs, window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{session_catchup.rs, session_picker_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{improvement_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{interrupt_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, history_panel_authority.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{local_submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/{assistant_checkpoints.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{panel_shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{history_anchors.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{session_commands_ui.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{client_diagnostics.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs} ./crates/jcode-tui/src/tui/session_picker/{access.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{benchmark_io.rs, cloud_preview.rs, preview_chrome.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_chrome_tests.rs, preview_load.rs, preview_telemetry_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/cloud_preview/{projection_tests.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{native.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{ranking.rs} ./crates/jcode-tui/src/{video_export.rs}
// └── ./src/cli/commands/tests/{session_routing.rs}
//! Canonical session records, identity, history and focused lifecycle modules.
//!
//! Inbound tree: Agent, TUI and storage adapters -> Session and session modules.
//! Outbound tree: constructors -> field defaults; persistence -> snapshot/journal;
//! clone_policy and metadata reuse canonical state without provider runtime ownership.
use crate::id::{extract_session_name, new_id, new_memorable_session_id_avoiding};
use crate::message::{ContentBlock, Message, Role};
pub use crate::storage::{
    SessionCounts, SessionPresence, active_session_ids, find_active_session_id_by_pid,
    mark_streaming, session_counts, session_presence, streaming_session_ids, unmark_streaming,
    user_session_counts, user_session_presence,
};
use crate::storage::{active_pids_dir, register_active_pid, unregister_active_pid};

mod streaming;
mod window_closures;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
pub use streaming::StreamingGuard;
pub use window_closures::{clear_window_closed, recent_window_closures, record_window_closed};

pub use jcode_provider_core::AccountPin;
mod account_route;
mod agent_models;
mod clone_policy;
mod crash;
mod lookup;
pub use lookup::find_session_by_name_or_id;
mod creation;
mod initial_context;
use creation::{SessionStartupStub, current_working_dir_string};
mod journal;
mod lifecycle;
mod load_telemetry;
mod maintenance;
mod messages;
mod metadata;
mod persist_state;
mod profile;
mod provider_cache;
pub use metadata::MetadataCommitOutcome;
mod memory_profile;
mod model;
mod parallel_messages;
pub use parallel_messages::enable_daemon_snapshot_sharing;
mod persistence;
pub mod ports;
pub mod prewarm;
mod record;
pub use record::Session;
mod reload_handoff;
mod render;
mod rewind;
mod storage_paths;
mod transcript;
mod usage;
pub use crash::{
    CrashedSessionsInfo, detect_crashed_sessions, find_recent_crashed_sessions,
    recover_crashed_sessions, recover_crashed_sessions_by_ids,
};
pub use jcode_session_types::{
    EnvSnapshot, GitState, SessionImproveMode, SessionStatus, StoredCompactionState,
    StoredDisplayRole, StoredMemoryInjection, StoredMessage, StoredTokenUsage,
};
use journal::{PersistVectorMode, SessionJournalMeta, SessionPersistState};
pub use maintenance::prune_old_session_backups;
pub use memory_profile::SessionMemoryProfileSnapshot;
use memory_profile::{
    ContentBlockMemoryStats, SessionMemoryProfileCache, stored_message_json_bytes,
    summarize_blocks, summarize_message_content,
};
use model::SESSION_CONTEXT_PREFIX;
pub use model::{AgentModelOverrides, StoredReplayEvent, StoredReplayEventKind};
pub use render::{
    RenderedCompactedHistoryInfo, RenderedImage, RenderedImageAnchor, RenderedImageSource,
    RenderedMessage, has_rendered_images, is_attached_image_label_text, is_authentic_user_input,
    is_authentic_user_prompt, last_user_prompt, render_images, render_messages,
    render_messages_and_images, render_messages_and_images_with_compacted_history,
    summarize_tool_calls,
};
pub use storage_paths::session_journal_path_from_snapshot;
pub use usage::stored_token_usage;
pub(crate) mod resume_cache;
pub use reload_handoff::{
    has_reload_handoff, prune_expired_reload_handoffs, remove_reload_handoff, save_reload_handoff,
};
#[cfg(test)]
pub(crate) use storage_paths::session_path_in_dir;
use storage_paths::{estimate_json_bytes, persist_vector_mode_label};
pub use storage_paths::{session_exists, session_journal_path, session_path};
pub use transcript::{TranscriptSelection, TranscriptSnapshot};
pub use {jcode_session_types::prompt_title, persistence::drain_saves_for_shutdown};

#[path = "session/message_helpers.rs"]
mod message_helpers;
pub(crate) use message_helpers::display_role;
pub use message_helpers::{derive_session_provider_key, is_scheduled_task_message};
use message_helpers::{
    is_visible_conversation_message, message_has_tool_image, stored_messages_to_messages,
};

const MAX_SESSION_JOURNAL_BYTES: u64 = 512 * 1024;

/// Max number of environment snapshots to retain per session
const MAX_ENV_SNAPSHOTS: usize = 8;

#[path = "session_redaction.rs"]
mod redaction;
#[cfg(test)]
use redaction::redact_json_value;

mod remote_startup_snapshot;
use remote_startup_snapshot::RemoteStartupSessionSnapshot;

#[cfg(test)]
#[path = "session_tests/mod.rs"]
mod tests;

#[cfg(test)]
#[path = "session_tests/shared_compaction.rs"]
mod shared_compaction_tests;

#[cfg(test)]
#[path = "session_tests/shared_payload.rs"]
mod shared_payload_tests;
