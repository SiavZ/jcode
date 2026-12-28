// Purpose: Expose shared storage and report corrupt JSON and successful backup restoration to the base logger.
// Invariants: Delegate recovery to the shared reader and compile environment lock helpers only for tests or test-support.
// Outbound module/file tree:
// crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/storage/tests.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/storage.rs
// ├── ./crates/jcode-app-core/src/{account_slot_tests.rs, agent_tests.rs, agent_tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_credential_route_tests.rs, ambient.rs, ambient_tests.rs, catchup.rs}
// ├── ./crates/jcode-app-core/src/{mission.rs, notifications.rs, overnight.rs, restart_snapshot.rs, restart_snapshot_tests.rs}
// ├── ./crates/jcode-app-core/src/{serverless_client.rs, serverless_client_tests.rs, serverless_reverse_worker_tests.rs}
// ├── ./crates/jcode-app-core/src/{session_account_routes.rs, session_launch.rs, ssh_remote.rs, telemetry_tests.rs, update.rs}
// ├── ./crates/jcode-app-core/src/{update_metadata.rs} ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{handoff_live_output_tests.rs, idle_hibernation.rs, messages.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting_profile_tests.rs, serverless_route_safety_tests.rs, session_lease_check.rs}
// ├── ./crates/jcode-app-core/src/agent/{tool_handoff_contract_tests.rs, turn_streaming_mpsc_tests.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, checkpoint_input.rs, concurrency.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{concurrency_construction.rs, deferred_tools.rs, desktop_selfdev.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{guardrail_recovery.rs, interrupt_delivery.rs, mcp_exposure.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{memory_history.rs, network_disconnect_recovery.rs, prompt_state.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{response_recovery_tests.rs, rewind.rs, sdk_prompt_tests.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{stream_events.rs, stream_routes.rs, system_prompt_reminder.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/deferred_tools/{announcements.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/retention_readiness/{journey.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs} ./crates/jcode-app-core/src/ambient/{delivery.rs}
// ├── ./crates/jcode-app-core/src/ambient/{delivery_tests.rs, directives.rs, paths.rs, persistence.rs}
// ├── ./crates/jcode-app-core/src/ambient/{queue_transaction_tests.rs, runner_cycle.rs, runner_projection.rs, scheduler.rs}
// ├── ./crates/jcode-app-core/src/ambient/prompt/{observations.rs} ./crates/jcode-app-core/src/mobile_push/{delivery.rs}
// ├── ./crates/jcode-app-core/src/replay/{loading.rs, tests.rs} ./crates/jcode-app-core/src/server/{account_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_cli_tests.rs, account_startup_control.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_replay_tests.rs, await_members_state.rs, background_wake_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{checkpoint_tool_tests.rs, client_actions_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs, client_actions_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_04_tests.rs, client_actions_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_checkpoint_tests.rs, client_disconnect_grace_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_policy_tests.rs, client_lifecycle_cancel_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_catalog_retry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_lifecycle_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_03_tests.rs, client_lifecycle_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_lifecycle_tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_reconnect_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_capability_tests.rs, client_response_registry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state_tests.rs, client_subscribe_context.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_writer.rs, daemon.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_swarm_write.rs, debug_testers.rs, debug_testers_tests.rs, durable_state.rs}
// ├── ./crates/jcode-app-core/src/server/{feedback_role_tests.rs, group_transfer.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_live_turn_tests.rs, headless_recovery_tests.rs, idle_hibernation.rs}
// ├── ./crates/jcode-app-core/src/server/{lightweight_member_tests.rs, live_context_tests.rs, model_refresh.rs}
// ├── ./crates/jcode-app-core/src/server/{newest_reload_candidate_integration_tests.rs, provider_control_busy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_tests.rs, queue_tests.rs, recovered_assignment.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_marker_scope_tests.rs, reload_recovery.rs, reload_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_recovery_turns_tests.rs, reload_shutdown_intent_tests.rs, reload_state.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_state_tests.rs, reload_tests.rs, reload_trace.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_special_commands.rs, runtime_ssh_host.rs, runtime_ssh_loops.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_loops_tests.rs, runtime_ssh_sessions.rs, runtime_upgrade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{server_name_config.rs, session_end_identity_tests.rs, session_manager.rs}
// ├── ./crates/jcode-app-core/src/server/{session_manager_tests.rs, session_metadata.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot_clone_tests.rs, socket.rs, socket_endpoint.rs}
// ├── ./crates/jcode-app-core/src/server/{socket_handoff_tests.rs, socket_tests.rs, startup_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{startup_tests.rs, swarm_labels.rs, swarm_persistence.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_persistence_member.rs, swarm_persistence_tests.rs, t3_delivery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{tests.rs, usage_limit_resume_restore_tests.rs, usage_limit_resume_state.rs, util.rs}
// ├── ./crates/jcode-app-core/src/server/{window_closure_tests.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{capture.rs, pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{agent_profile.rs, agent_profile_sources.rs, agent_task.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{continuations.rs, control_requests.rs, interrupt_failures.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{mcp_controls.rs, profile_validation.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{provisional_session.rs, reattach.rs, runtime_usage.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{shutdown_recovery.rs, shutdown_recovery_replays.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{stream_coalescing.rs, system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, readiness.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs, multiple_live_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs, session_mcp.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs, recovery.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{cancellation.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{visible.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{visible.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{commands.rs, diagnostics.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs, transcript_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/headless_durable_recovery_tests/{resume_and_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{daemon_stop.rs, reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/lifecycle/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs, service_tier.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, turn_end.rs, worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{workflow.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence/{recovery.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence_tests/{backups.rs, migration.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/conversation/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{handoff_tests.rs, progress_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/conversation/{native_history_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation_part_01.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{lookup.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{context.rs} ./crates/jcode-app-core/src/tool/ambient/{schedule_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{applet_tests.rs, bash.rs, bash_promoted_tests.rs, bash_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{bash_utf8_truncation_tests.rs, bridge_reload.rs, client_approval.rs, codemode.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate_schema_tests.rs, config_edit_notice_tests.rs, edit_stats.rs, file_diff.rs}
// ├── ./crates/jcode-app-core/src/tool/{goal_tests.rs, lsp_special_file_tests.rs, lsp_tests.rs, mcp_inspect.rs}
// ├── ./crates/jcode-app-core/src/tool/{mcp_remote_management_tests.rs, mcp_tests.rs, panel_tests.rs, plugin_mcp_refresh.rs}
// ├── ./crates/jcode-app-core/src/tool/{remote_exec_tests.rs, sdk_tests.rs, session_search.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search_part_01_tests.rs, side_panel_tests.rs, skill_generation.rs}
// ├── ./crates/jcode-app-core/src/tool/{skill_tests.rs, tests_additional_tests.rs, tests_part_01.rs, tests_part_02.rs}
// ├── ./crates/jcode-app-core/src/tool/{tests_part_05.rs, todo.rs, todo_execution_tests.rs, todo_name_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{todo_pause_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{background_timeouts.rs, client_identity.rs, delete_gate.rs, foreground.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{handoff.rs, progress_reporting.rs, session_environment.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{assign_next.rs, assignment.rs, background_wait.rs, end_to_end.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/memory/{tests.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{approval_tests.rs, effect_tests.rs, execution_guard.rs, grant_store.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{guard_tests.rs, sandbox_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_lock.rs, build_requests.rs, mod.rs, reconcile_bootstrap_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{reload.rs, reload_manifest_tests.rs, reload_timeout_tests.rs, setup.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{tests.rs, tests_additional_tests.rs, ui_diff.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/tests/{builds.rs, reconciliation.rs, session_actions.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{execution.rs, external.rs, opencode.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs, sdk.rs, sdk_prompt_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/todo/{execution.rs} ./crates/jcode-app-core/src/tool/todo_tests/{completion.rs}
// ├── ./crates/jcode-app-core/src/tool/todo_tests/{hierarchy.rs, plan_writes.rs}
// ├── ./crates/jcode-base/src/account_login/{local_identity.rs, tests.rs} ./crates/jcode-base/src/{agent_def.rs}
// ├── ./crates/jcode-base/src/{agent_def_tests.rs, agent_profile.rs, applets.rs, browser.rs, browser_session_tests.rs}
// ├── ./crates/jcode-base/src/{browser_tests.rs, claude_live.rs, client_focus.rs, client_input.rs, cloud_environment.rs}
// ├── ./crates/jcode-base/src/{compaction_budget_tests.rs, compaction_tests_additional_tests.rs, companion_client.rs}
// ├── ./crates/jcode-base/src/{config_color_tests.rs, config_latex_tests.rs, config_preference_tests.rs, config_tests.rs}
// ├── ./crates/jcode-base/src/{config_tests_additional_tests.rs, copilot_usage.rs, detected_emails.rs, embedding.rs}
// ├── ./crates/jcode-base/src/{file_history.rs, file_history_acl_tests.rs, file_history_assistant_tests.rs}
// ├── ./crates/jcode-base/src/{file_history_link_count.rs, file_history_listing_tests.rs, file_history_tests.rs}
// ├── ./crates/jcode-base/src/{file_history_windows_owner_tests.rs, gmail.rs, hooks_tests.rs, import_sqlite_budget_tests.rs}
// ├── ./crates/jcode-base/src/{import_tests.rs, instruction_sources.rs, instruction_sources_tests.rs, lib.rs, memory.rs}
// ├── ./crates/jcode-base/src/{memory_agent_tests.rs, memory_log.rs, memory_tests.rs, mobile_sync.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_backoff_tests.rs, mobile_sync_helpers_01.rs, mobile_sync_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_tests_additional_tests.rs, model_pricing.rs, model_usage.rs, opencode_db.rs}
// ├── ./crates/jcode-base/src/{plugin.rs, plugin_components_tests_fixture.rs, process_title.rs, project_trust.rs}
// ├── ./crates/jcode-base/src/{provider_activity.rs, provider_activity_oauth.rs, provider_catalog_tests.rs}
// ├── ./crates/jcode-base/src/{recent_session_index.rs, registry.rs, registry_tests.rs, runtime_memory_log_tests.rs}
// ├── ./crates/jcode-base/src/{safety.rs, scratch_maintenance.rs, session.rs, session_telemetry.rs, side_panel.rs}
// ├── ./crates/jcode-base/src/{side_panel_tests.rs, sidecar_part_01_tests.rs, sidecar_part_02_tests.rs, skill_overrides.rs}
// ├── ./crates/jcode-base/src/{skill_tests.rs, soft_interrupt_store.rs, subscription_catalog.rs, todo.rs}
// ├── ./crates/jcode-base/src/{transcript_sample.rs} ./crates/jcode-base/src/artifacts/{migration_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_control_tests.rs, account_pin_tests.rs, account_pins.rs, account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename.rs, account_pool_rename_tests.rs, account_selector_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_store.rs, antigravity.rs, claude.rs, claude_cli_completion.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_binding.rs, claude_external_refresh.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_selection_tests.rs, claude_grant_store_part_1_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_grant_store_tests.rs, claude_publication_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_refresh_transaction_part_1_tests.rs, claude_refresh_transaction_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_replacement_tests.rs, claude_saved_grants.rs, claude_saved_grants_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_shared_grant_tests.rs, claude_source_store.rs, claude_source_store_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_standalone_usage_tests.rs, claude_tests.rs, codex.rs, codex_refresh_cas_tests.rs}
// ├── ./crates/jcode-base/src/auth/{codex_replacement_tests.rs, codex_tests.rs, copilot.rs, copilot_auth_tests.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_enterprise_tests.rs, copilot_login.rs, copilot_login_link_tests.rs}
// ├── ./crates/jcode-base/src/auth/{credential_sources.rs, cursor.rs, cursor_tests.rs, env_facts.rs, external_tests.rs}
// ├── ./crates/jcode-base/src/auth/{gemini.rs, gemini_tests.rs, google.rs, oauth_refresh_cas_tests.rs, refresh_coordinator.rs}
// ├── ./crates/jcode-base/src/auth/{refresh_state.rs, router_transfer.rs, status_cache.rs, status_cache_tests.rs}
// ├── ./crates/jcode-base/src/auth/{test_sandbox.rs, tests.rs, validation.rs}
// ├── ./crates/jcode-base/src/auth/antigravity/{tests.rs} ./crates/jcode-base/src/auth/claude/{accounts.rs, external.rs}
// ├── ./crates/jcode-base/src/auth/claude_refresh_transaction_tests/{aliases.rs}
// ├── ./crates/jcode-base/src/auth/claude_shared_grant_tests/{admission.rs}
// ├── ./crates/jcode-base/src/auth/claude_tests/{external.rs} ./crates/jcode-base/src/auth/codex/{credentials.rs}
// ├── ./crates/jcode-base/src/auth/copilot/{token_files.rs} ./crates/jcode-base/src/auth/copilot_auth_tests/{files.rs}
// ├── ./crates/jcode-base/src/auth/external/{formats.rs, profile_tests.rs, sources.rs}
// ├── ./crates/jcode-base/src/auth/google/{login.rs, tests.rs} ./crates/jcode-base/src/auth/lifecycle_tests/{mod.rs}
// ├── ./crates/jcode-base/src/auth/muse/{store.rs} ./crates/jcode-base/src/auth/oauth/{claude_profile.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{basic.rs} ./crates/jcode-base/src/auth/oauth_tests/flow/{refresh.rs}
// ├── ./crates/jcode-base/src/auth/refresh_state/{tests.rs} ./crates/jcode-base/src/auth/tests/{commands_and_cache.rs}
// ├── ./crates/jcode-base/src/auth/tests/{login_sources.rs, provider_status.rs}
// ├── ./crates/jcode-base/src/auth/transfer/{cloud.rs, local.rs} ./crates/jcode-base/src/auth/transfer/cloud/{import.rs}
// ├── ./crates/jcode-base/src/background/{reload.rs} ./crates/jcode-base/src/background/reload/{tests.rs}
// ├── ./crates/jcode-base/src/browser_tests/{installation.rs, launch.rs, probes.rs}
// ├── ./crates/jcode-base/src/cloud_environment/{tests.rs} ./crates/jcode-base/src/compaction/{persistence_tests.rs}
// ├── ./crates/jcode-base/src/config/{cache.rs, config_file.rs, config_hotkeys.rs, config_migrations.rs}
// ├── ./crates/jcode-base/src/config/{config_preference_tests.rs, config_trust.rs, role_transaction_tests.rs, trust_tests.rs}
// ├── ./crates/jcode-base/src/config_tests/{default_provider.rs, display.rs, hooks_and_tools.rs, persistence.rs, reload.rs}
// ├── ./crates/jcode-base/src/external_auth/{rerun_safety_tests.rs} ./crates/jcode-base/src/file_history_tests/{attributes.rs}
// ├── ./crates/jcode-base/src/file_history_tests/{permissions.rs, recovery.rs, transcript.rs}
// ├── ./crates/jcode-base/src/gateway/{authority.rs, control_tests.rs, registry.rs} ./crates/jcode-base/src/goal/{store.rs}
// ├── ./crates/jcode-base/src/hooks/{native_process_tests.rs, observer_dispatch_tests.rs, swarm_identity_gate_tests.rs}
// ├── ./crates/jcode-base/src/hooks/plugin_hooks/{tests.rs} ./crates/jcode-base/src/import/{claude_tests.rs, discovery.rs}
// ├── ./crates/jcode-base/src/import/{opencode.rs, sqlite_resume_tests.rs, takeover_tests.rs, transcript_tests.rs}
// ├── ./crates/jcode-base/src/import/{transcripts.rs} ./crates/jcode-base/src/jev/{transport_tests.rs}
// ├── ./crates/jcode-base/src/live_tests/{ledger.rs} ./crates/jcode-base/src/mcp/manager/{scope_tests.rs}
// ├── ./crates/jcode-base/src/mcp/{manager_part_01_tests.rs, oauth.rs, oauth_part_01_tests.rs, plugin_config_tests.rs}
// ├── ./crates/jcode-base/src/mcp/{plugin_source_tests.rs, process_isolation_tests.rs, project_approval.rs, protocol_tests.rs}
// ├── ./crates/jcode-base/src/mcp/{schema_cache.rs, schema_cache_tests.rs, trust_tests.rs}
// ├── ./crates/jcode-base/src/mcp/pool/{tests.rs} ./crates/jcode-base/src/mcp/protocol/{config.rs, environment_tests.rs}
// ├── ./crates/jcode-base/src/mcp/protocol/{import_tests.rs, load.rs, precedence_tests.rs, sources.rs}
// ├── ./crates/jcode-base/src/mcp/remote/{reconnect_tests.rs} ./crates/jcode-base/src/memory/{extraction.rs}
// ├── ./crates/jcode-base/src/memory/{extraction_tests.rs, graph_store.rs}
// ├── ./crates/jcode-base/src/memory/pending/{scoped_tests.rs} ./crates/jcode-base/src/memory_jev/{selection_tests.rs}
// ├── ./crates/jcode-base/src/mobile_runner/{cloud.rs} ./crates/jcode-base/src/mobile_runner_local_tests/{session_actions.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{auto_enable.rs, background_tests.rs, state.rs, wire_payload.rs}
// ├── ./crates/jcode-base/src/mobile_sync/background_tests/{sidecar_refresh.rs, uploads.rs}
// ├── ./crates/jcode-base/src/mobile_sync_tests/{images.rs, notifications.rs, structured.rs}
// ├── ./crates/jcode-base/src/model_pricing/{parsing_tests.rs, tests.rs} ./crates/jcode-base/src/model_usage/{tests.rs}
// ├── ./crates/jcode-base/src/opencode_db/{wal_tests.rs} ./crates/jcode-base/src/plugin/{activation.rs, data.rs}
// ├── ./crates/jcode-base/src/process_memory/{allocator.rs} ./crates/jcode-base/src/prompt/{guidance.rs, sections.rs}
// ├── ./crates/jcode-base/src/provider/account_failover/{exhaustion.rs} ./crates/jcode-base/src/provider/{activation.rs}
// ├── ./crates/jcode-base/src/provider/{antigravity.rs, bedrock_placeholder_default_tests.rs, catalog_memo.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_tests.rs, chatgpt_web.rs, chatgpt_web_tests.rs, jcode.rs, openai.rs}
// ├── ./crates/jcode-base/src/provider/chatgpt_web_instance/{chrome.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_metadata_tests.rs, catalog_scope_tests.rs, catalog_store.rs}
// ├── ./crates/jcode-base/src/provider/models/{hydration_tests.rs, model_catalog_state.rs, ownership_tests.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{tests.rs} ./crates/jcode-base/src/provider/tests/{anthropic_scopes.rs}
// ├── ./crates/jcode-base/src/provider/tests/{catalog_subscription.rs, environment.rs, model_metadata.rs, model_resolution.rs}
// ├── ./crates/jcode-base/src/provider/tests/{openai_credentials.rs, subscription_policy.rs}
// ├── ./crates/jcode-base/src/provider_activity/{tests.rs} ./crates/jcode-base/src/provider_catalog_tests/{credentials.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{login.rs, models.rs}
// ├── ./crates/jcode-base/src/recent_session_index/{resume_tests.rs} ./crates/jcode-base/src/runtime_memory_log/{journal.rs}
// ├── ./crates/jcode-base/src/session/{agent_models.rs, clone_policy_tests.rs, crash.rs, creation.rs, lifecycle.rs, lookup.rs}
// ├── ./crates/jcode-base/src/session/{maintenance.rs, metadata_tests.rs, persistence.rs, prewarm.rs, reload_handoff.rs}
// ├── ./crates/jcode-base/src/session/{resume_cache.rs, storage_paths.rs, streaming.rs, window_closures.rs}
// ├── ./crates/jcode-base/src/session/crash/{batch_crash_tests.rs, scan.rs}
// ├── ./crates/jcode-base/src/session/crash/batch_crash_tests/{resume.rs}
// ├── ./crates/jcode-base/src/session/persistence/{load.rs, save.rs} ./crates/jcode-base/src/session_tests/{mod.rs}
// ├── ./crates/jcode-base/src/session_tests/{shared_compaction.rs, tool_image_decay.rs}
// ├── ./crates/jcode-base/src/skill/{import.rs, loading.rs, plugins.rs} ./crates/jcode-base/src/skill_tests/{plugins.rs}
// ├── ./crates/jcode-base/src/storage/{tests.rs} ./crates/jcode-base/src/subscription_catalog/{tests.rs}
// ├── ./crates/jcode-base/src/todo/{persistence.rs, snapshot.rs} ./crates/jcode-base/src/todo/persistence/{tests.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_fable_reset.rs, anthropic_response.rs, antigravity.rs, cache_snapshot_tests.rs}
// ├── ./crates/jcode-base/src/usage/{compatible_reports.rs, credential_cache_tests.rs, credential_keys.rs, disk_cache.rs}
// ├── ./crates/jcode-base/src/usage/{flight_tests.rs, remote_accounts.rs, startup_snapshot.rs}
// ├── ./crates/jcode-base/src/usage/cache/{account_snapshot_tests.rs} ./crates/jcode-base/src/usage/disk_cache/{locks.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/{tests.rs, transfer.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/tests/{deadlines.rs} ./crates/jcode-base/src/usage/local_activity/{tests.rs}
// ├── ./crates/jcode-base/src/usage/openai_reset/{automatic.rs, tests.rs}
// ├── ./crates/jcode-base/src/usage/startup_snapshot/{tests.rs} ./crates/jcode-base/src/usage/tests/{account_credentials.rs}
// ├── ./crates/jcode-base/src/usage/tests/{accounts.rs} ./crates/jcode-companion/src/{lid_override.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{transport.rs} ./crates/jcode-provider-copilot-runtime/src/{catalog.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{copilot_tests.rs, enterprise_tests.rs, lifecycle.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{endpoint.rs, tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{catalog_cache.rs, cursor_tests.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{catalog.rs, catalog_tests.rs, developer_api_tests.rs, gemini_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding_tests.rs, openai_tests.rs, openai_usage_recording.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_ws_cancel_recovery.rs, tenant_native_tests.rs, tenant_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{transport_scope_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/account_binding_tests/{catalog_binding.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{account_refresh.rs, cache_affinity.rs, cancelled_replay.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{catalog_tiers.rs, http_idle.rs, models_state.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{opaque_recovery.rs, overload_retry.rs, parsing_tools.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_budget_payloads.rs, persistent_cancellation.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_prefix.rs, persistent_terminal.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{reasoning_payloads.rs, response_endpoints.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{socket_identity.rs, socket_state.rs, terminal_recovery.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{web_catalog_notification.rs, web_catalog_review.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{websocket_prewarm.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openai_compatible_runtime.rs, openrouter_tests.rs, profile_config.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot_tests.rs, azure.rs, login_input.rs, muse_stale_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_tests.rs, profile_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_command_unit_tests.rs, auth_account_commands_tests.rs, auth_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{cloud_environment.rs, commands_cloud_tests.rs, commands_desktop.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_metadata_tests.rs, commands_review_clone_tests.rs, commands_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{helpers_tests.rs, hotkey_feedback.rs, inline_interactive.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, inline_interactive_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_flow.rs, onboarding_repair.rs, remote_effort_tests.rs, remote_header_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, serverless_recovery.rs, shortcut_hints.rs, support.rs, swarm_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/{ui_prefs.rs} ./crates/jcode-tui/src/tui/app/auth_remote/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/cloud_environment/{tests.rs} ./crates/jcode-tui/src/tui/app/commands/{agents.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs, request.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{clipboard_helper.rs, widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{cloud_resume_tests.rs, remote_catalog.rs, resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard_paste_tests.rs, inline_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{startup.rs} ./crates/jcode-tui/src/tui/app/remote/{reconnect.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{reconnect_context_tests.rs, turn_identity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs} ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/{finished_cycles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{background_todo_dependencies.rs, cache_retention_routes.rs, jump_to_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{keybinding_hot_reload.rs, latex_command.rs, long_session_todo_mouse.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_effort_step.rs, onboarding_sim.rs, provider_env.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_05.rs, remote_header_hint_facts.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{retained_cache_warning_tests.rs, skill_startup.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_live_worker_lane_tests.rs, voice_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{command_dispatch.rs, panel_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/{reload_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, login_and_usage.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01.rs, picker_route_priority.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{clear_view_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{diagram_layout.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs, wheel_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{cerebras_login.rs, login_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{test_environment.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{background_rows.rs, pinned_layout.rs, todo_expansion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_hit_testing.rs, todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_tests.rs, screenshot.rs, session_picker_scope_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_search_tests.rs, session_picker_selection_intent_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_tests_additional_tests.rs, theme_detect.rs}
// ├── ./crates/jcode-tui/src/tui/cloud_git/{tests.rs, transport.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{benchmark_io.rs, loading_scope_tests.rs, loading_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{loading_tests_additional_tests.rs, saved_placement.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{disk_cache.rs, mobile_inventory.rs, mobile_inventory_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/tests/{benchmarks.rs, disk_cache.rs, external.rs, native.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/tests/{opencode.rs, search.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/transcript_search/tests/{selection.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{ranking.rs, scrolling.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/header_tests/{model_and_auth.rs} ./crates/jcode-tui/src/tui/ui_messages/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{cloud_directories.rs, prepare.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{reasoning_history.rs, thinking.rs} ./crates/jcode-voice/src/{dictation.rs}
// ├── ./crates/jcode-voice/src/{dictation_tests.rs} ./crates/jcode-voice/src/dictation/{clients.rs}
// ├── ./src/cli/acp/tests/{session_attach.rs} ./src/cli/auth_test/{report_output.rs} ./src/cli/cloud_managed/{ssh_config.rs}
// ├── ./src/cli/cloud_managed/{tests.rs} ./src/cli/{cloud_move.rs, cloud_session_ops.rs, commands.rs, dispatch_tests.rs}
// ├── ./src/cli/{hot_exec.rs, provider_init_tests.rs, startup.rs} ./src/cli/cloud_move/{checkout_restore.rs, cli.rs}
// ├── ./src/cli/cloud_move/{credentials.rs, departure.rs, export.rs, host_markers.rs, location.rs, machine_facts.rs}
// ├── ./src/cli/cloud_move/{receive.rs, return_session.rs, return_state.rs, session_install.rs}
// ├── ./src/cli/cloud_move/transport/{preflight.rs} ./src/cli/cloud_replace/{tests.rs} ./src/cli/cloud_session_ops/{tests.rs}
// ├── ./src/cli/commands/cloud_sessions/{config.rs, sync.rs} ./src/cli/commands/menubar/{sandbox.rs}
// ├── ./src/cli/commands/{provider_setup.rs, todo_followup.rs} ./src/cli/commands/provider_setup/{tests.rs}
// ├── ./src/cli/commands/tests/{auth_test_planning.rs, auto_poke_followups.rs, background_completions.rs}
// ├── ./src/cli/commands/tests/{one_shot_sessions.rs, run_dependencies.rs, session_routing.rs}
// ├── ./src/cli/commands/todo_followup/{todo_state.rs} ./src/cli/dispatch/tests/{server_lifecycle.rs}
// ├── ./src/cli/hot_exec/{restart.rs, source_update.rs} ./src/cli/login/{azure.rs, gemini.rs, openai_compatible.rs, tests.rs}
// ├── ./src/cli/login/{vendor_flows.rs} ./src/cli/login/google/{transactional_tests.rs}
// ├── ./src/cli/login/scriptable/{complete_oauth.rs, pending.rs} ./src/cli/login/tests/{claude_code_reuse.rs}
// ├── ./src/cli/login/tests/{claude_identity.rs, muse_login.rs, pending_login.rs} ./src/cli/provider_init/{api_key_consent.rs}
// ├── ./src/cli/ssh_transport/tests/{ssh_command.rs} ./src/cli/startup/{update_check.rs}
// └── ./src/cli/tui_launch/{cloud_resume.rs}
#![cfg_attr(test, allow(clippy::items_after_test_module))]

pub use jcode_storage::*;

use anyhow::Result;
use serde::de::DeserializeOwned;
use std::path::Path;

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    jcode_storage::read_json_with_recovery_handler(path, |event| match event {
        jcode_storage::StorageRecoveryEvent::CorruptPrimary { path, error } => {
            crate::logging::warn(&format!(
                "Corrupt JSON at {}, trying backup: {}",
                path.display(),
                error
            ));
        }
        jcode_storage::StorageRecoveryEvent::RecoveredFromBackup { backup_path } => {
            crate::logging::info(&format!("Recovered from backup: {}", backup_path.display()));
        }
    })
}

#[cfg(any(test, feature = "test-support"))]
mod test_support;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::*;

#[cfg(test)]
mod tests;
