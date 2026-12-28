// Purpose: Expose the shared environment interface at the existing base crate path.
// Invariants: Delegate all environment behavior to the core module without maintaining separate state.
// Outbound module/file tree:
// crates/jcode-base/src/env.rs
// └── crates/jcode-core/src/env.rs
// Inbound consuming file tree:
// crates/jcode-base/src/env.rs
// ├── ./crates/jcode-app-core/src/{account_slot_tests.rs, agent_tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_credential_route_tests.rs, restart_snapshot_tests.rs, serverless_client.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime_tests.rs, session_account_routes.rs, session_rebuild.rs}
// ├── ./crates/jcode-app-core/src/{telemetry_tests.rs} ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{idle_hibernation.rs, messages.rs, serverless_route_safety_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_tests.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, checkpoint_input.rs, concurrency.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{concurrency_construction.rs, desktop_selfdev.rs, memory_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{prompt_state.rs, retention_readiness.rs, rewind.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{stream_events.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/retention_readiness/{journey.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{api_routes.rs, identity.rs}
// ├── ./crates/jcode-app-core/src/replay/{tests.rs} ./crates/jcode-app-core/src/server/{account_startup_replay_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, available_models_cache_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_01_tests.rs, client_actions_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_03_tests.rs, client_actions_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_resume_tests.rs, client_disconnect_grace_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_policy_tests.rs, client_lifecycle_cancel_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_catalog_retry_tests.rs, client_lifecycle_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_state_tests.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_control_tests.rs, comm_plan_tests.rs, comm_report_durability_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_def_tests.rs, comm_session_agent_hook_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_policy_tests.rs, comm_spawn_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync_summary_tests.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_swarm_write.rs, debug_testers_tests.rs, feedback_role_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{group_transfer_tests.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_live_turn_tests.rs, headless_recovery_tests.rs, lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{lightweight_member_tests.rs, live_context_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{newest_reload_candidate_integration_tests.rs, provider_control_busy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_tests.rs, queue_tests.rs, recovered_assignment.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_marker_scope_tests.rs, reload_recovery_tests.rs, reload_state_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_tests.rs, reload_trace.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_upgrade_tests.rs, session_accounts_tests.rs, session_manager_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot_clone_tests.rs, socket.rs, socket_handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{socket_tests.rs, startup_tests.rs, swarm_agent_defs.rs, swarm_agent_policy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_cascade_tests.rs, swarm_hooks.rs, swarm_mutation_state_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_owner_tests.rs, swarm_persistence_status_tests.rs, swarm_persistence_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_spawn_profile_tests.rs, tests.rs, usage_limit_resume_restore_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{window_closure_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, reload.rs, reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{resume.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{session_mcp.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{cancellation.rs, overload.rs, resume_bookkeeping.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{usage_limit_resume.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{model_updates.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/lifecycle/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, turn_end.rs, worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{workflow.rs}
// ├── ./crates/jcode-app-core/src/server/session_accounts_tests/{pinning.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_completion_tests/{resume.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_owner_tests/{status.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/tests/{assignments.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{bootstrap.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/conversation/{native_history_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation_part_01.rs, rolling_handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{schedule_tests.rs} ./crates/jcode-app-core/src/tool/{applet_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{bash_tests.rs, communicate_schema_tests.rs, communicate_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{config_edit_notice_tests.rs, edit_stats.rs, file_diff.rs, goal_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{lsp_special_file_tests.rs, lsp_test_fixture.rs, lsp_tests.rs, panel_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{plugin_mcp_refresh.rs, session_search_part_01_tests.rs, side_panel_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{skill_tests.rs, tests_part_01.rs, tests_part_02.rs, tests_part_05.rs}
// ├── ./crates/jcode-app-core/src/tool/{todo_execution_tests.rs, todo_name_tests.rs, todo_pause_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/memory/{tests.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{effect_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{tests.rs} ./crates/jcode-app-core/src/tool/todo_tests/{completion.rs}
// ├── ./crates/jcode-app-core/src/tool/todo_tests/{hierarchy.rs, plan_writes.rs}
// ├── ./crates/jcode-base/src/account_login/{tests.rs} ./crates/jcode-base/src/{agent_def_tests.rs, agent_profile.rs}
// ├── ./crates/jcode-base/src/{applets.rs, browser_session_tests.rs, browser_tests.rs, client_focus.rs}
// ├── ./crates/jcode-base/src/{compaction_budget_tests.rs, config_color_tests.rs, config_latex_tests.rs}
// ├── ./crates/jcode-base/src/{config_preference_tests.rs, config_tests.rs, config_tests_additional_tests.rs}
// ├── ./crates/jcode-base/src/{copilot_usage.rs, file_history_tests.rs, goal_tests.rs, hooks_tests.rs}
// ├── ./crates/jcode-base/src/{import_sqlite_budget_tests.rs, import_tests.rs, lib.rs, memory_agent_tests.rs, memory_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_backoff_tests.rs, mobile_sync_tests.rs, plugin_components_tests_fixture.rs}
// ├── ./crates/jcode-base/src/{process_title.rs, project_trust_tests.rs, prompt_tests.rs, provider_catalog_muse_tests.rs}
// ├── ./crates/jcode-base/src/{provider_catalog_tests.rs, registry_tests.rs, runtime_memory_log_tests.rs}
// ├── ./crates/jcode-base/src/{session_telemetry.rs, side_panel_tests.rs, sidecar_tests.rs, skill_overrides.rs}
// ├── ./crates/jcode-base/src/{skill_tests.rs, soft_interrupt_store_tests.rs, todo_native_tests.rs}
// ├── ./crates/jcode-base/src/artifacts/{migration_tests.rs} ./crates/jcode-base/src/auth/{account_pins_fixture_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename_tests.rs, azure.rs, claude_cli_completion_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_refresh_part_1_tests.rs, claude_external_refresh_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_grant_store_tests.rs, claude_publication_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_refresh_transaction_tests.rs, claude_replacement_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_source_store_tests.rs, claude_tests.rs, codex_refresh_cas_tests.rs}
// ├── ./crates/jcode-base/src/auth/{codex_replacement_tests.rs, codex_tests.rs, copilot_auth_tests.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_enterprise_tests.rs, cursor.rs, cursor_tests.rs, external_tests.rs}
// ├── ./crates/jcode-base/src/auth/{gemini_tests.rs, lifecycle_activation.rs, muse_tests.rs, oauth_refresh_cas_tests.rs}
// ├── ./crates/jcode-base/src/auth/{provider_keys_1_tests.rs, test_sandbox.rs, tests.rs}
// ├── ./crates/jcode-base/src/auth/antigravity/{tests.rs} ./crates/jcode-base/src/auth/claude_tests/{external.rs}
// ├── ./crates/jcode-base/src/auth/copilot_auth_tests/{files.rs} ./crates/jcode-base/src/auth/external/{profile_tests.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs, mod.rs, ranking.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{mod.rs} ./crates/jcode-base/src/auth/tests/{login_sources.rs}
// ├── ./crates/jcode-base/src/auth/tests/{provider_status.rs} ./crates/jcode-base/src/browser_tests/{installation.rs}
// ├── ./crates/jcode-base/src/browser_tests/{launch.rs, probes.rs} ./crates/jcode-base/src/cloud_environment/{tests.rs}
// ├── ./crates/jcode-base/src/config/{config_preference_tests.rs, role_transaction_tests.rs, trust_tests.rs}
// ├── ./crates/jcode-base/src/config/env_overrides/{services.rs} ./crates/jcode-base/src/config_tests/{default_provider.rs}
// ├── ./crates/jcode-base/src/config_tests/{display.rs, hooks_and_tools.rs, persistence.rs, reload.rs}
// ├── ./crates/jcode-base/src/external_auth/{rerun_safety_tests.rs} ./crates/jcode-base/src/gateway/{control_tests.rs}
// ├── ./crates/jcode-base/src/hooks/{native_process_tests.rs, observer_dispatch_tests.rs, swarm_identity_gate_tests.rs}
// ├── ./crates/jcode-base/src/hooks/plugin_hooks/{qualification_tests.rs, tests.rs}
// ├── ./crates/jcode-base/src/jev/{transport_tests.rs} ./crates/jcode-base/src/live_tests/{tests.rs}
// ├── ./crates/jcode-base/src/mcp/{manager_part_01_tests.rs, oauth_part_01_tests.rs, plugin_config_tests.rs}
// ├── ./crates/jcode-base/src/mcp/{plugin_source_tests.rs, process_isolation_tests.rs, protocol_tests.rs, trust_tests.rs}
// ├── ./crates/jcode-base/src/mcp/pool/{tests.rs} ./crates/jcode-base/src/mcp/protocol/{environment_tests.rs, import_tests.rs}
// ├── ./crates/jcode-base/src/mcp/protocol/{precedence_tests.rs} ./crates/jcode-base/src/mcp/remote/{reconnect_tests.rs}
// ├── ./crates/jcode-base/src/memory/pending/{scoped_tests.rs} ./crates/jcode-base/src/memory_jev/{selection_tests.rs}
// ├── ./crates/jcode-base/src/message/tests/{redaction.rs} ./crates/jcode-base/src/model_pricing/{parsing_tests.rs, tests.rs}
// ├── ./crates/jcode-base/src/model_usage/{tests.rs} ./crates/jcode-base/src/opencode_db/{wal_tests.rs}
// ├── ./crates/jcode-base/src/prompt_tests/{agents.rs, guidance.rs} ./crates/jcode-base/src/provider/{activation.rs}
// ├── ./crates/jcode-base/src/provider/{bedrock_placeholder_default_tests.rs, catalog_routes_tests.rs, chatgpt_web_tests.rs}
// ├── ./crates/jcode-base/src/provider/{openai.rs, runtime_switch.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_metadata_tests.rs, catalog_scope_tests.rs, ownership_tests.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{tests.rs} ./crates/jcode-base/src/provider/startup/{bootstrap.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_pins.rs, account_routing_pool.rs, agent_failover.rs}
// ├── ./crates/jcode-base/src/provider/tests/{anthropic_scopes.rs, catalog_memo.rs, catalog_subscription.rs, claude_code.rs}
// ├── ./crates/jcode-base/src/provider/tests/{compatible_identity.rs, context_budget.rs, credential_defaults.rs}
// ├── ./crates/jcode-base/src/provider/tests/{environment.rs, external_auth_refresh.rs, fallback_failover.rs}
// ├── ./crates/jcode-base/src/provider/tests/{fork_identity.rs, issue_534_profile_preservation.rs, model_resolution.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution_additional_tests.rs, openai_credentials.rs, pool_billing.rs}
// ├── ./crates/jcode-base/src/provider/tests/{pool_targets.rs, profile_catalog.rs, profile_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{resolution_cases_1_tests.rs, route_identity.rs, route_transitions.rs}
// ├── ./crates/jcode-base/src/provider/tests/{runtime_delegation.rs, session_binding.rs, startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{subscription_policy.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/provider_activity/{tests.rs}
// ├── ./crates/jcode-base/src/provider_catalog/{profile_env.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{credentials.rs, login.rs, models.rs}
// ├── ./crates/jcode-base/src/recent_session_index/{resume_tests.rs} ./crates/jcode-base/src/safety/{tests.rs}
// ├── ./crates/jcode-base/src/session/{agent_models.rs, clone_policy_tests.rs, metadata_tests.rs, prewarm.rs}
// ├── ./crates/jcode-base/src/session/{reload_handoff.rs} ./crates/jcode-base/src/session/crash/{batch_crash_tests.rs}
// ├── ./crates/jcode-base/src/session/crash/batch_crash_tests/{resume.rs} ./crates/jcode-base/src/session_tests/{mod.rs}
// ├── ./crates/jcode-base/src/session_tests/{shared_compaction.rs} ./crates/jcode-base/src/skill_tests/{plugins.rs}
// ├── ./crates/jcode-base/src/storage/{tests.rs} ./crates/jcode-base/src/subscription_catalog/{runtime_env.rs, tests.rs}
// ├── ./crates/jcode-base/src/todo/{lane_sync_tests.rs} ./crates/jcode-base/src/todo/persistence/{tests.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_response.rs, cache_snapshot_tests.rs, claude_refresh_source_tests.rs}
// ├── ./crates/jcode-base/src/usage/{credential_cache_tests.rs, flight_tests.rs}
// ├── ./crates/jcode-base/src/usage/cache/{account_snapshot_tests.rs} ./crates/jcode-base/src/usage/disk_cache/{tests.rs}
// ├── ./crates/jcode-base/src/usage/tests/{account_credentials.rs, accounts.rs}
// ├── ./crates/jcode-base/tests/{claude_import_integration.rs} ./crates/jcode-companion/src/{server.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{enterprise_tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{cursor_tests.rs} ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{providers.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{gemini_tests.rs}
// ├── ./crates/jcode-provider-grok-build-runtime/src/tests/{chat_proxy.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding.rs, account_binding_tests.rs, openai_credentials_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_tests.rs, openai_usage_recording.rs, transport_scope_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/account_binding_tests/{catalog_binding.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{muse_native_tests.rs, openai_compatible_runtime.rs, openrouter_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{profile_detection.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot_tests.rs, muse_stale_tests.rs, muse_tests.rs, profile_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{tests.rs} ./crates/jcode-tui/src/tui/app/{auth_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_metadata_tests.rs, commands_review_clone_tests.rs, commands_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, ui_prefs.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{runtime_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{ssh_sessions_tests.rs} ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, jump_to_bottom.rs, keybinding_hot_reload.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{latex_command.rs, provider_env.rs, release_history.rs, reload_handoff.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, resume_selection_intent.rs, rewind_boundaries.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{skill_startup.rs, ssh_remote.rs, state_model_poke_03.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{voice_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_account_switch_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, login_and_usage.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_live_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{picker_route_priority.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_01.rs, provider_route_picker_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{subscription_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{badge_partial_selection.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/{model_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{test_environment.rs}
// ├── ./crates/jcode-tui/src/tui/{focus_carryover.rs} ./crates/jcode-tui/src/tui/ui_header/{header_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/header_tests/{model_and_auth.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{system_message_tests.rs} ./crates/jcode-voice/src/{tests.rs}
// ├── ./src/cli/acp/tests/{session_attach.rs} ./src/cli/auth_test/{report_output.rs} ./src/cli/cloud_env/{tests.rs}
// ├── ./src/cli/cloud_managed/{tests.rs} ./src/cli/commands/provider_setup/{tests.rs}
// ├── ./src/cli/commands/report_info/{tests.rs} ./src/cli/commands/tests/{auth_test_planning.rs, auto_poke_followups.rs}
// ├── ./src/cli/commands/tests/{background_completions.rs, fixtures.rs, one_shot_sessions.rs} ./src/cli/{dispatch.rs}
// ├── ./src/cli/{dispatch_tests.rs, hot_exec.rs, provider_init.rs, provider_init_tests.rs, startup.rs, terminal.rs}
// ├── ./src/cli/dispatch/{api_bridge.rs, default_launch.rs, server_commands.rs} ./src/cli/dispatch/tests/{server_lifecycle.rs}
// ├── ./src/cli/hot_exec/{install_update.rs, restart.rs} ./src/cli/login/google/{transactional_tests.rs}
// ├── ./src/cli/login/{tests.rs} ./src/cli/login/tests/{claude_code_reuse.rs, claude_identity.rs, muse_login.rs}
// ├── ./src/cli/login/tests/{pending_login.rs} ./src/cli/provider_init/{auto_detection.rs, login_bootstrap.rs}
// ├── ./src/cli/provider_init/tests/{explicit_credentials.rs, external_auth_consent.rs, profile_env.rs, runtime_init.rs}
// └── ./src/cli/tui_launch/{cloud_resume.rs}
pub use jcode_core::env::*;
