// Purpose: Expose shared message types, notifications, images and filters and build assistant reasoning blocks.
// Invariants: Retain readable reasoning once and preserve signed provider thinking when replay is enabled.
// Outbound module/file tree:
// crates/jcode-base/src/message.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/message/images.rs
// ├── crates/jcode-base/src/message/notifications.rs
// ├── crates/jcode-base/src/message/parsing.rs
// ├── crates/jcode-base/src/message/redaction.rs
// ├── crates/jcode-base/src/message/tests.rs
// ├── crates/jcode-base/src/message/video.rs
// └── crates/jcode-message-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/message.rs
// ├── ./crates/jcode-app-core/examples/{serverless_parity_acceptance.rs} ./crates/jcode-app-core/src/{agent.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests.rs, agent_tests_additional_tests.rs, agent_tests_credential_route_tests.rs}
// ├── ./crates/jcode-app-core/src/{catchup.rs, mobile_push_summary.rs, replay.rs, serverless_runtime_tests.rs}
// ├── ./crates/jcode-app-core/src/{session_account_routes.rs} ./crates/jcode-app-core/src/agent/{cache_monitor_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_request.rs, compaction.rs, compaction_context_limit_tests.rs, environment.rs}
// ├── ./crates/jcode-app-core/src/agent/{idle_hibernation.rs, interrupts.rs, messages.rs, model_usage_tests.rs, prompting.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting_profile_tests.rs, prompting_recovery_tests.rs, provider.rs}
// ├── ./crates/jcode-app-core/src/agent/{provider_metadata_tests.rs, relayed_round_tests.rs, response_recovery.rs}
// ├── ./crates/jcode-app-core/src/agent/{retry_rollback_usage_tests.rs, serverless_route_safety_tests.rs, session_access.rs}
// ├── ./crates/jcode-app-core/src/agent/{stream_request_preparation.rs, streaming.rs, swarm_reminder_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{tool_handoff.rs, tool_handoff_contract_tests.rs, tools.rs, turn_announcements.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_history.rs, turn_loops_tests.rs, turn_network_recovery_mpsc.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_helpers.rs, turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_tests.rs, turn_token_usage_tests.rs, turn_usage.rs}
// ├── ./crates/jcode-app-core/src/agent/cache_request/{tests.rs} ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs, tool_definitions.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs, events.rs, response.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_ownership/{swarm_nudge.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{display.rs, driver.rs, events.rs, response.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, cache_session_affinity.rs, checkpoint_input.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{concurrency.rs, deferred_tools.rs, desktop_selfdev.rs, mcp_remote_cache.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{memory_history.rs, native_agent_route.rs, network_disconnect_recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{retention_readiness.rs, rewind.rs, session_accounts.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{soft_interrupt_images.rs, system_prompt_reminder.rs, tool_streaming.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/native_agent_route/{serverless_relay.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/{replay_guard.rs, usage_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{interleave.rs, usage.rs}
// ├── ./crates/jcode-app-core/src/catchup/{tests.rs} ./crates/jcode-app-core/src/network_retry/{classification.rs}
// ├── ./crates/jcode-app-core/src/protocol_tests/{misc_events.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, background_task_event_tests.rs, background_tasks.rs}
// ├── ./crates/jcode-app-core/src/server/{background_wake_tests.rs, checkpoint_tool_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_metadata_tests.rs, client_actions_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs, client_actions_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_resume_tests.rs, client_checkpoint_tests.rs, client_comm_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_input_shell.rs}
// ├── ./crates/jcode-app-core/src/server/{client_target_attach_tests.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_live_turn_tests.rs, headless_recovery.rs, headless_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{history_provider_tests.rs, idle_hibernation.rs, live_context_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{live_status.rs, live_wake_tests.rs, mobile_local_tests.rs, model_refresh.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control.rs, provider_control_busy_tests.rs, provider_control_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{queue_tests.rs, runtime_ssh_loops.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_upgrade_tests.rs, session_accounts_tests.rs, session_manager_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot_clone_tests.rs, startup_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{startup_tests.rs, tests.rs, usage_limit_resume_race_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_restore_tests.rs, usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_services.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/headless_live_turn_tests/{wake_delivery.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs, eligibility.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{completion.rs, conversation.rs, exec_worker.rs, exec_worker_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{gateway_provider.rs, handoff_tests.rs, inference.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{inference_routing_tests.rs, live_relay.rs, progress_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{worker_callback_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/conversation/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/tests/{receipts.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exec_worker/{drain_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/inference/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/live_relay/{progress.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{route_receipts.rs, worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{byok.rs, conversation.rs, conversation_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{hosted_search_tests.rs, native_transport.rs, swarm_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{turn_usage.rs, turn_usage_tests.rs, worker_inference.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/byok/{completion.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/conversation/{receipts.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs, migrate_pin_identity_tests.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{compaction.rs, compaction_outcome_tests.rs, compaction_tests.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{export.rs, service_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{history.rs} ./crates/jcode-app-core/src/tool/{agentgrep_search_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{batch.rs, bg.rs, communicate_tests.rs, conversation_search.rs, remote_exec.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search.rs, session_search_filters.rs, session_search_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search_part_02_tests.rs, skill_generation_tests.rs, tests_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/bg/{actions.rs, wait.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{end_to_end.rs} ./crates/jcode-app-core/src/tool/feedback/{report.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{guard_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{delivery_tests.rs, inference.rs, protocol.rs, worker.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/tests/{session_actions.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{results.rs} ./crates/jcode-base/src/agent_profile/{worker.rs}
// ├── ./crates/jcode-base/src/{background.rs, compaction.rs, compaction_budget_tests.rs, compaction_native_usage_tests.rs}
// ├── ./crates/jcode-base/src/{compaction_tests.rs, compaction_tests_additional_tests.rs, compaction_transfer.rs}
// ├── ./crates/jcode-base/src/{file_history_assistant_tests.rs, file_history_conversation.rs, file_history_listing_tests.rs}
// ├── ./crates/jcode-base/src/{file_history_tests.rs, import.rs, import_sqlite_budget_tests.rs, import_tests.rs, lib.rs}
// ├── ./crates/jcode-base/src/{memory_agent.rs, memory_agent_tests.rs, memory_prompt.rs, memory_tests.rs, session.rs}
// ├── ./crates/jcode-base/src/{session_redaction.rs, sidecar_part_02_tests.rs} ./crates/jcode-base/src/bus/{payloads.rs}
// ├── ./crates/jcode-base/src/compaction/{accounting.rs, background.rs, persistence_tests.rs, recovery.rs, recovery_tests.rs}
// ├── ./crates/jcode-base/src/compaction/{strategy.rs, summary_generation.rs}
// ├── ./crates/jcode-base/src/file_history_tests/{transcript.rs} ./crates/jcode-base/src/import/{claude.rs}
// ├── ./crates/jcode-base/src/import/{content_conversion.rs, history.rs, opencode.rs, sqlite_resume_tests.rs}
// ├── ./crates/jcode-base/src/import/{takeover_tests.rs, transcript_tests.rs, transcripts.rs}
// ├── ./crates/jcode-base/src/mcp/{trust.rs} ./crates/jcode-base/src/memory/{extraction_tests.rs, retrieval.rs}
// ├── ./crates/jcode-base/src/message/{images.rs, notifications.rs, tests.rs}
// ├── ./crates/jcode-base/src/message/tests/{notifications.rs, redaction.rs, tools.rs}
// ├── ./crates/jcode-base/src/model_usage/{serving_route_tests.rs} ./crates/jcode-base/src/provider/{compaction.rs}
// ├── ./crates/jcode-base/src/provider/{completion.rs, credit_failover.rs, dispatch.rs, dispatch_estimation_tests.rs}
// ├── ./crates/jcode-base/src/provider/{jcode.rs, mod.rs, openai_request.rs, provider_impl.rs, request.rs, stream_peek.rs}
// ├── ./crates/jcode-base/src/provider/{stream_start.rs, tests.rs} ./crates/jcode-base/src/provider/multi_provider/{retry.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_failover.rs, account_failover_api_pin.rs, account_pins.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_routing_pool.rs, agent_failover.rs, auth_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{billing_failover.rs, catalog_discovery.rs, claude_code.rs, context_budget.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution.rs, openai_credentials.rs, runtime_delegation.rs}
// ├── ./crates/jcode-base/src/provider/tests/{session_binding.rs} ./crates/jcode-base/src/session/{clone_policy_tests.rs}
// ├── ./crates/jcode-base/src/session/{crash.rs, initial_context.rs, memory_profile.rs, message_helpers.rs, messages.rs}
// ├── ./crates/jcode-base/src/session/{metadata_tests.rs, persistence.rs, profile.rs, provider_cache.rs, record.rs}
// ├── ./crates/jcode-base/src/session/{reload_handoff.rs, render.rs, stored_message_metadata.rs}
// ├── ./crates/jcode-base/src/session/{stored_message_metadata_tests.rs, transcript.rs}
// ├── ./crates/jcode-base/src/session/crash/batch_crash_tests/{resume.rs}
// ├── ./crates/jcode-base/src/session/render/{final_text_original.rs, final_text_tests.rs, history.rs}
// ├── ./crates/jcode-base/src/session/render/{image_context_original.rs, image_context_tests.rs, prompt_count_tests.rs}
// ├── ./crates/jcode-base/src/session/render/{response_stats.rs, tools.rs, user_input.rs}
// ├── ./crates/jcode-base/src/session_tests/{cases.rs, cases_additional_tests.rs, compaction_elision.rs, export_redaction.rs}
// ├── ./crates/jcode-base/src/session_tests/{export_sharing.rs, memory_profile_tests.rs, reasoning_render_tests.rs}
// ├── ./crates/jcode-base/src/session_tests/{shared_compaction.rs, shared_payload.rs, tool_image_decay.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{display_roles.rs, history_window.rs, images.rs, journal_compaction.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{journal_metadata.rs, journal_recovery.rs, metadata.rs, rewind.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{snapshots.rs, startup.rs}
// ├── ./crates/jcode-base/tests/{claude_import_integration.rs} ./crates/jcode-provider-cursor-runtime/src/{agent_transport.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{cursor_tests.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{antigravity.rs, claude.rs, compatible.rs, native.rs, stream.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{tests.rs, tools.rs}
// ├── ./crates/jcode-provider-doctor/src/{live_provider_probes_tool_replay.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{history_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot_tests.rs} ./crates/jcode-tui/src/tui/app/{commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_cloud_tests.rs, commands_compact_tests.rs, commands_improve.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_manual_subagent.rs, commands_metadata_tests.rs, commands_overnight.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review.rs, commands_review_clone_tests.rs, commands_tests.rs, debug_script.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_tests.rs, jarvis_listen.rs, local.rs, observe.rs, prelude.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote.rs, remote_notifications_presentation.rs, remote_tests.rs, response_output.rs}
// ├── ./crates/jcode-tui/src/tui/app/{runtime_types.rs, shared_names.rs, terminal_title.rs, tests_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_fields.rs, turn_memory.rs} ./crates/jcode-tui/src/tui/app/commands/{poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{destinations.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_fixtures.rs} ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{shell_commands.rs} ./crates/jcode-tui/src/tui/app/local/{background.rs, events.rs}
// ├── ./crates/jcode-tui/src/tui/app/observe/{events.rs} ./crates/jcode-tui/src/tui/app/remote/{kv_cache_miss_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, turn_identity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs, injections.rs, notifications.rs, progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{stream.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_attribution.rs, cache_diagnostics.rs, cache_retention_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_usage.rs, chatgpt_web_efforts.rs, command_suggestions_cache.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{daemon_poke.rs, image_placeholder_commands.rs, input_image_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{kv_cache_provider_identity.rs, local_account_route_pins.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{long_transcript_scroll_perf.rs, merge_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_recent_project_tests.rs, overnight_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_additional_tests.rs, retained_cache_warning_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_boundaries.rs, rewind_checkpoint.rs, rewind_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{slash_command_boundaries.rs, ssh_remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{improvement_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_02.rs, remote_loop_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{connection_phases.rs, interrupted_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{part_01.rs, remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{observe_tools.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, remote_debug_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{catalog_activity.rs, part_01.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{local_submission.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_01.rs, paste_ownership_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/{assistant_checkpoints.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{git_widgets.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/{part_02.rs} ./crates/jcode-tui/src/tui/app/turn/{response.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{debug_events.rs} ./crates/jcode-tui/src/tui/{core.rs, dialog_tasks.rs}
// ├── ./crates/jcode-tui/src/tui/{memory_profile.rs, mod.rs, mod_helpers_01.rs, render_state.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_messages_tool_rendering.rs, ui_todo_changes.rs, ui_tools.rs}
// ├── ./crates/jcode-tui/src/tui/dialog/{task_output.rs} ./crates/jcode-tui/src/tui/ui_diff/{change_counts.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_file_diff/{cache.rs} ./crates/jcode-tui/src/tui/ui_header/{header_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{background_progress.rs, background_task.rs, edit_tool_diff_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{inline_diff_tests.rs, scheduled_run_tests.rs, swarm_notification.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_assessment_update_tests.rs, todo_tool_output_tests.rs, tool_card_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{tool_failure_row_tests.rs, tool_render_tests.rs, tool_row_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tools/{summary.rs, summary_actions.rs, summary_agents.rs, summary_files.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tools/{usage_header.rs} ./src/bin/memory_recall_bench/{query_replay.rs, topic_gate.rs}
// ├── ./src/bin/tui_bench/{bench_state.rs, session_import.rs, tui_state.rs} ./src/cli/acp/jcode_ext/{background_tasks.rs}
// ├── ./src/cli/acp/jcode_ext_tests/{observer.rs} ./src/cli/auth_test/{tool_smoke.rs}
// ├── ./src/cli/commands/{json_output_usage_tests.rs, run_agent.rs} ./src/cli/commands/tests/{background_completions.rs}
// └── ./src/cli/commands/tests/{one_shot_sessions.rs} ./src/cli/{commands_json_output.rs, commands_tests.rs}
use jcode_background_types::{
    BackgroundTaskCompleted, BackgroundTaskProgressEvent, BackgroundTaskStatus,
};

pub use jcode_message_types::{
    CacheControl, CacheWriteTtls, ConnectionPhase, ContentBlock, InputShellResult, Message,
    NO_REPLY_STOP_REASON, Role, SharedContent, StreamEvent, TOOL_OUTPUT_MISSING_TEXT, ToolCall,
    ToolDefinition, cache_relevant_message_hashes, cache_relevant_message_value,
    cache_relevant_messages, ends_with_fresh_user_turn, extend_stable_hash,
    messages_with_dynamic_system_context, provider_native, replace_text_suffix, sanitize_tool_id,
    stable_message_hash,
};

mod redaction;
pub use redaction::{redact_preview_secrets, redact_secrets};
mod parsing;
pub use parsing::{
    ParsedBackgroundTaskNotification, ParsedBackgroundTaskProgressNotification,
    ParsedBackgroundTaskStartedNotification, is_background_task_notification_content,
    parse_background_task_notification_markdown,
    parse_background_task_progress_notification_markdown,
    parse_background_task_started_notification_markdown,
};
mod notifications;
pub mod video;
pub use notifications::{
    background_task_display_label, background_task_status_notice,
    format_background_task_notification_markdown, format_background_task_progress_markdown,
    format_background_task_stalled_markdown, format_input_shell_result_markdown,
    format_model_refresh_progress_markdown, input_shell_status_notice, strip_ansi_escape_sequences,
};

mod images;
pub use images::{
    GENERATED_IMAGE_MAX_AUTO_VISION_BYTES, GENERATED_IMAGE_TOOL_NAME,
    generated_image_rendered_image, generated_image_summary, generated_image_tool_input,
    generated_image_visual_context_blocks,
};

pub use jcode_session_types::transcript::hosted_swarm_wait_outcome;

/// For old relays without typed delivery metadata only. New deliveries retain
/// their source independently of the provider-facing user role.
pub fn legacy_display_role(text: &str) -> Option<crate::session::StoredDisplayRole> {
    jcode_session_types::transcript::legacy_display_role(text).or_else(|| {
        crate::todo::is_auto_poke_message(text).then_some(crate::session::StoredDisplayRole::System)
    })
}

/// Persist the model's reasoning for an assistant turn.
///
/// This always keeps a readable, history-only copy of the reasoning in the
/// transcript (`ContentBlock::ReasoningTrace`) so the thinking can be recalled
/// or debugged later. When `store_replay_context` is set, it *additionally*
/// stores the provider-specific replay block (`AnthropicThinking` /
/// `Reasoning`) that the provider needs echoed back on subsequent turns. To
/// avoid storing the same readable text twice, the history trace is skipped
/// when the replay block already captured the identical readable reasoning.
pub fn push_reasoning_blocks(
    blocks: &mut Vec<ContentBlock>,
    provider_name: &str,
    reasoning_content: &str,
    reasoning_signature: Option<&str>,
    store_replay_context: bool,
) {
    if reasoning_content.is_empty() {
        return;
    }

    // Whether the replay block we stored already contains the readable text.
    let mut readable_replay_stored = false;
    if store_replay_context {
        if provider_name.eq_ignore_ascii_case("anthropic")
            || provider_name.eq_ignore_ascii_case("claude")
        {
            if let Some(signature) = reasoning_signature.filter(|s| !s.is_empty()) {
                blocks.push(ContentBlock::AnthropicThinking {
                    thinking: reasoning_content.to_string(),
                    signature: signature.to_string(),
                });
                readable_replay_stored = true;
            }
        } else if provider_name.eq_ignore_ascii_case("openai") {
            // OpenAI native reasoning items carry encrypted content, not readable
            // text, so a separate history trace is still required below.
        } else {
            blocks.push(ContentBlock::Reasoning {
                text: reasoning_content.to_string(),
            });
            readable_replay_stored = true;
        }
    }

    if !readable_replay_stored {
        blocks.push(ContentBlock::ReasoningTrace {
            text: reasoning_content.to_string(),
        });
    }
}

#[cfg(test)]
mod tests;
