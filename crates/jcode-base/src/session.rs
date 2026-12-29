// Purpose: Expose the canonical record and register lifecycle, storage, rendering and test modules.
// Invariants: Preserve public session paths and isolate test-only helpers and fixtures from normal builds.
// Outbound module/file tree:
// crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session/account_route.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/claude_input.rs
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
// ├── ./crates/jcode-app-core/src/{agent.rs, agent_tests_additional_tests.rs, agent_tests_credential_route_tests.rs, build.rs}
// ├── ./crates/jcode-app-core/src/{catchup.rs, overnight.rs, replay.rs, restart_snapshot.rs, restart_snapshot_tests.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime.rs, session_account_routes.rs, session_accounts.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor.rs, cache_monitor_tests.rs, compaction.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs, conversation_reset.rs, environment.rs}
// ├── ./crates/jcode-app-core/src/agent/{history_state.rs, idle_hibernation.rs, interrupts.rs, lifecycle.rs, messages.rs}
// ├── ./crates/jcode-app-core/src/agent/{model_usage_tests.rs, planning.rs, prompting.rs, prompting_profile_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting_recovery_tests.rs, provider.rs, provider_metadata_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{provider_prewarm.rs, response_recovery.rs, retry_rollback_usage_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{runtime_recovery.rs, serverless_route_safety_tests.rs, session_access.rs}
// ├── ./crates/jcode-app-core/src/agent/{session_lease_check.rs, session_memory_extraction.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent/{startup_accounts.rs, status.rs, stream_lifecycle.rs, stream_request_preparation.rs}
// ├── ./crates/jcode-app-core/src/agent/{streaming.rs, swarm_reminder_tests.rs, turn_announcements.rs, turn_history.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_loops_tests.rs, turn_network_recovery_blocking.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_network_recovery_mpsc.rs, turn_token_usage_tests.rs, turn_usage.rs, utils.rs}
// ├── ./crates/jcode-app-core/src/agent/compaction/{recovery.rs} ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs}
// ├── ./crates/jcode-app-core/src/agent/messages/{attempt_usage.rs} ./crates/jcode-app-core/src/agent/provider/{selection.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{settings.rs} ./crates/jcode-app-core/src/agent/status/{output_tail_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs} ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{response.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs, response.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{checkpoint_input.rs, concurrency.rs, concurrency_construction.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{interrupt_delivery.rs, memory_history.rs, native_agent_route.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{prompt_state.rs, rewind.rs, session_accounts.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{system_prompt_reminder.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/{usage_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{interleave.rs, usage.rs}
// ├── ./crates/jcode-app-core/src/ambient/prompt/{observations.rs} ./crates/jcode-app-core/src/ambient/{runner_delivery.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_live_delivery_tests.rs, runner_tests.rs}
// ├── ./crates/jcode-app-core/src/catchup/{tests.rs} ./crates/jcode-app-core/src/mobile_push/{payload.rs}
// ├── ./crates/jcode-app-core/src/replay/{tests.rs} ./crates/jcode-app-core/src/replay/tests/{receipts.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{capture.rs, identity.rs, pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_cli_tests.rs, account_startup_replay_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_socket_tests.rs, checkpoint_tool_tests.rs, client_actions.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_metadata_tests.rs, client_actions_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs, client_actions_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_04_tests.rs, client_checkpoint_assistant_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_checkpoint_tests.rs, client_disconnect_cleanup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_lifecycle_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_03_tests.rs, client_lifecycle_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_subscribe.rs, client_lifecycle_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_reconnect_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_capability_tests.rs, client_response_registry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_resume_all.rs, client_session.rs, client_session_tests.rs, client_state.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state_tests.rs, client_subscribe_context.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_transfer.rs, client_turn_execution.rs, client_turn_runner.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_memory_efficiency_tests.rs, debug_tests.rs, feedback_role_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, headless_durable_recovery_tests.rs, headless_recovery.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery_tests.rs, history_paging.rs, history_provider_label.rs}
// ├── ./crates/jcode-app-core/src/server/{history_provider_tests.rs, lifecycle.rs, lightweight_member.rs}
// ├── ./crates/jcode-app-core/src/server/{lightweight_member_tests.rs, live_context_tests.rs, live_turn.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_busy_tests.rs, queue_tests.rs, reload_recovery_shutdown.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_snapshots.rs, runtime_mcp.rs, runtime_ssh_loops.rs, runtime_ssh_sessions.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_upgrade.rs, runtime_upgrade_tests.rs, session_accounts_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_manager.rs, session_manager_tests.rs, session_transfer_snapshot.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot_clone_tests.rs, startup_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{t3_delivery_tests.rs, turn_failover_helpers_01.rs, turn_failover_instance_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{window_closure_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{agent_profile.rs, agent_profile_sources.rs, continuations.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{control_requests.rs, profile_validation.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{provisional_session.rs, reattach.rs, sdk_callbacks.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{shutdown_recovery.rs, shutdown_recovery_replays.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, restore.rs, resume.rs, subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, reload.rs, reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{catalog.rs, history.rs, history_window.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs, recovery.rs}
// ├── ./crates/jcode-app-core/src/server/headless_durable_recovery_tests/{resume_and_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{daemon_stop.rs, reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs, execution.rs, wake.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_switch.rs, auth_selection.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/session_accounts_tests/{pinning.rs}
// ├── ./crates/jcode-app-core/src/server/state/{interrupts.rs} ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{interleaves.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation.rs, swarm_part_01.rs, turn_handoff.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{export.rs, lookup.rs, metadata.rs, service_tests.rs, services.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{tests.rs} ./crates/jcode-app-core/src/tool/agentgrep/{history.rs}
// ├── ./crates/jcode-app-core/src/tool/{conversation_search.rs, creation_policy_tests.rs, session_search.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search_filters.rs, session_search_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_lock.rs, launch.rs, mod.rs, reconcile_bootstrap_tests.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{session_support.rs}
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
// ├── ./crates/jcode-base/src/mobile_runner_local_tests/{session_actions.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{background_tests.rs, wire_payload.rs}
// ├── ./crates/jcode-base/src/mobile_sync/background_tests/{sidecar_refresh.rs, uploads.rs}
// ├── ./crates/jcode-base/src/mobile_sync_tests/{bounded_wire_tests.rs, images.rs, notifications.rs, structured.rs}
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
// ├── ./crates/jcode-base/tests/{claude_import_integration.rs} ./crates/jcode-tui/src/tui/app/{catchup.rs, commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_improve.rs, commands_manual_subagent.rs, commands_metadata_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review.rs, commands_review_clone_tests.rs, input_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{pending_actions.rs, prelude.rs, replay_export.rs, replay_export_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay_live.rs, retained_contract_tests.rs, runtime_types.rs, session_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance_merge.rs, state_ui_messages_overnight.rs, tui_lifecycle_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_initial_state.rs, tui_lifecycle_remote_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime.rs, tui_lifecycle_runtime_session.rs, tui_lifecycle_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_panel.rs, turn_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{metadata.rs, navigation.rs, session.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_improve/{prompts.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs, prompts.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs} ./crates/jcode-tui/src/tui/app/debug_profile/{owned.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{agent_models.rs, session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{reasoning_region.rs, submission.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_02.rs, remote_loop_commands.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/turn/{response.rs} ./crates/jcode-tui/src/tui/backend/{startup_connection.rs}
// ├── ./crates/jcode-tui/src/tui/{memory_profile.rs, mod_helpers_01.rs, render_state.rs, session_picker.rs}
// ├── ./crates/jcode-tui/src/tui/{workspace_client.rs} ./crates/jcode-tui/src/tui/session_picker/{access.rs, benchmark_io.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{cloud_preview.rs, preview_chrome.rs, preview_chrome_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_load.rs, preview_telemetry_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/cloud_preview/{projection_tests.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{native.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{ranking.rs} ./crates/jcode-tui/src/tui/ui_prepare/{body_incremental.rs}
// ├── ./crates/jcode-tui/src/{video_export.rs} ./src/bin/memory_recall_bench/{query_replay.rs, topic_gate.rs}
// ├── ./src/bin/tui_bench/{session_import.rs, tui_state.rs} ./src/cli/acp/jcode_ext/{worker_history.rs}
// ├── ./src/cli/acp/tests/{session_attach.rs} ./src/cli/auth_test/{tool_smoke.rs} ./src/cli/{cloud_move.rs}
// ├── ./src/cli/{cloud_session_ops.rs, commands.rs, dispatch.rs, startup.rs} ./src/cli/cloud_move/{cli.rs, departure.rs}
// ├── ./src/cli/cloud_move/{export.rs, receive.rs, return_session.rs, session_install.rs} ./src/cli/commands/{live_session.rs}
// ├── ./src/cli/commands/{menubar.rs} ./src/cli/commands/menubar/{macos.rs}
// ├── ./src/cli/commands/tests/{background_completions.rs, one_shot_sessions.rs, session_routing.rs}
// ├── ./src/cli/dispatch/{default_launch.rs, server_commands.rs} ./src/cli/dispatch/tests/{server_lifecycle.rs}
// └── ./src/cli/terminal/{session_crash.rs} ./src/cli/tui_launch/{session_picker.rs}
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
pub mod claude_input;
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
pub use persistence::{SaveOutcome, SessionSaveError};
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
