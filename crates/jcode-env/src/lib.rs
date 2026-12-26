// Purpose: Expose the shared environment overlay, scoped changes, platform directories and child command helpers.
// Invariants: Keep the crate-root API stable and export Tokio command helpers only with the tokio feature.
// Outbound module/file tree:
// crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/directories.rs
// ├── crates/jcode-env/src/guard.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-env/src/process.rs
// ├── crates/jcode-env/src/tests.rs
// └── crates/jcode-env/src/unicode.rs
// Inbound consuming file tree:
// crates/jcode-env/src/lib.rs
// ├── ./crates/jcode-app-core/examples/{serverless_parity_acceptance.rs} ./crates/jcode-app-core/src/{account_slot_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_additional_tests.rs, agent_tests_credential_route_tests.rs, ambient_tests.rs}
// ├── ./crates/jcode-app-core/src/{channel.rs, mobile_push.rs, notifications.rs, notifications_tests.rs, overnight.rs}
// ├── ./crates/jcode-app-core/src/{perf.rs, restart_snapshot_tests.rs, serverless_client.rs, serverless_client_tests.rs}
// ├── ./crates/jcode-app-core/src/{serverless_reverse_worker_tests.rs, serverless_runtime.rs, session_account_routes.rs}
// ├── ./crates/jcode-app-core/src/{session_launch.rs, session_rebuild.rs, session_window.rs, ssh_remote.rs}
// ├── ./crates/jcode-app-core/src/{stdin_detect_tests.rs, telemetry_tests.rs, update.rs, update_dev_guard.rs}
// ├── ./crates/jcode-app-core/src/{update_termux.rs, update_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs, idle_hibernation.rs, messages.rs, tool_history.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_tests.rs, utils.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, checkpoint_input.rs, concurrency.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{concurrency_construction.rs, desktop_selfdev.rs, memory_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{native_agent_route.rs, prompt_state.rs, rewind.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{stream_events.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/retention_readiness/{journey.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{identity.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/channel/{tests.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{payload.rs} ./crates/jcode-app-core/src/mobile_push_tests/{payload_tests.rs}
// ├── ./crates/jcode-app-core/src/notifications/{desktop.rs} ./crates/jcode-app-core/src/perf/{platform.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/replay/{tests.rs} ./crates/jcode-app-core/src/server/{account_startup_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_01_tests.rs, client_actions_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_03_tests.rs, client_actions_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_resume_tests.rs, client_disconnect_grace_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_cancel_resume_tests.rs, client_lifecycle_catalog_retry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_session_mcp.rs, client_state_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_target_attach_tests.rs, client_writer.rs, debug_command_exec.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_memory_efficiency_tests.rs, debug_swarm_read.rs, debug_swarm_write.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_testers.rs, debug_testers_tests.rs, debug_tests.rs, feedback_role_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, group_transfer_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_durable_recovery_tests.rs, headless_live_turn_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery_tests.rs, input_shell_output.rs, jade_relay.rs, lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{lightweight_member_tests.rs, live_context_tests.rs, memory_monitor.rs}
// ├── ./crates/jcode-app-core/src/server/{newest_reload_candidate_integration_tests.rs, provider_control_busy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_tests.rs, queue_tests.rs, recovered_assignment.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_marker_scope_tests.rs, reload_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_recovery_turns_tests.rs, reload_shutdown_intent_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_state_tests.rs, reload_tests.rs, reload_trace.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_upgrade.rs, runtime_upgrade_tests.rs, server_name_config.rs}
// ├── ./crates/jcode-app-core/src/server/{session_manager_tests.rs, session_transfer_snapshot_clone_tests.rs, socket.rs}
// ├── ./crates/jcode-app-core/src/server/{socket_endpoint.rs, socket_handoff_tests.rs, socket_tests.rs, startup_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_agent_defs.rs, swarm_agent_policy_tests.rs, swarm_cascade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_hooks.rs, swarm_mutation_state_tests.rs, swarm_owner_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_persistence.rs, swarm_persistence_status_tests.rs, swarm_persistence_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_spawn_profile_tests.rs, swarm_tests.rs, t3_delivery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{t3_thread_post.rs, tests.rs, usage_limit_resume_restore_tests.rs, util.rs}
// ├── ./crates/jcode-app-core/src/server/{window_closure_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{continuations.rs, reattach.rs, shutdown_recovery.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, reload.rs, reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{resume.rs, working_dir.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{session_mcp.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/lifecycle/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, turn_end.rs, worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{workflow.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{retention.rs, status_broadcast.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_completion_tests/{resume.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_owner_tests/{status.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence/{recovery.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_todo_link/tests/{assignments.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{bootstrap.rs, handoff_tests.rs, inference.rs, inference_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{progress_tests.rs, routing_catalog_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/conversation/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/handoff/{vault_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/inference/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/byok/{completion.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/conversation/{native_history_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation_part_01.rs, gateway_process.rs, live_routes_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{rolling_handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/session_launch/{runtime_context_tests.rs, windows.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{schedule_tests.rs} ./crates/jcode-app-core/src/tool/{applet_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{apply_patch_tests.rs, bash.rs, bash_destructive_gate.rs, bash_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{bash_utf8_truncation_tests.rs, bg_delivery_tests.rs, bridge_reload.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate_schema_tests.rs, communicate_tests.rs, config_edit_notice_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{edit_stats.rs, file_diff.rs, goal_tests.rs, lsp.rs, lsp_special_file_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{lsp_tests.rs, panel_tests.rs, patch_tests.rs, plugin_mcp_refresh.rs, remote_exec.rs}
// ├── ./crates/jcode-app-core/src/tool/{remote_exec_helpers_01.rs, session_http.rs, session_http_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_search_part_01_tests.rs, side_panel_tests.rs, skill_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{tests_part_01.rs, tests_part_02.rs, tests_part_05.rs, todo_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{todo_name_tests.rs, todo_pause_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/bash/{execution.rs} ./crates/jcode-app-core/src/tool/bash_tests/{delete_gate.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/lsp/{config.rs}
// ├── ./crates/jcode-app-core/src/tool/memory/{tests.rs} ./crates/jcode-app-core/src/tool/policy/{sandbox.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{sandbox_tests.rs} ./crates/jcode-app-core/src/tool/remote_exec/{connection.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{worker.rs, worker_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_execution.rs, build_requests.rs, logs.rs, session_support.rs, setup.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{status.rs, tests.rs, ui_diff.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision_stdio.rs}
// ├── ./crates/jcode-app-core/src/tool/todo_tests/{completion.rs, hierarchy.rs, plan_writes.rs}
// ├── ./crates/jcode-app-core/src/update/{checks.rs, install.rs} ./crates/jcode-base/examples/{voice_intent_latency.rs}
// ├── ./crates/jcode-base/src/account_login/{tests.rs} ./crates/jcode-base/src/{agent_def_tests.rs, agent_profile.rs}
// ├── ./crates/jcode-base/src/{applets.rs, browser.rs, browser_attestation_tests.rs, browser_detect.rs}
// ├── ./crates/jcode-base/src/{browser_native_host.rs, browser_safari.rs, browser_session.rs, browser_session_tests.rs}
// ├── ./crates/jcode-base/src/{browser_tests.rs, browser_update.rs, claude_live.rs, client_focus.rs}
// ├── ./crates/jcode-base/src/{compaction_budget_tests.rs, companion_client.rs, config_color_tests.rs, config_latex_tests.rs}
// ├── ./crates/jcode-base/src/{config_preference_tests.rs, config_tests.rs, config_tests_additional_tests.rs}
// ├── ./crates/jcode-base/src/{copilot_usage.rs, external_auth.rs, file_history_tests.rs, github.rs, gmail.rs, goal_tests.rs}
// ├── ./crates/jcode-base/src/{import_sqlite_budget_tests.rs, import_tests.rs, inherited_children.rs, jev.rs}
// ├── ./crates/jcode-base/src/{memory_agent_tests.rs, memory_jev_tests.rs, memory_tests.rs, mobile_runner.rs}
// ├── ./crates/jcode-base/src/{mobile_runner_process_tests.rs, mobile_sync_backoff_tests.rs, mobile_sync_tests.rs}
// ├── ./crates/jcode-base/src/{model_pricing.rs, opencode_db.rs, opencode_db_tests.rs, platform.rs, platform_tests.rs}
// ├── ./crates/jcode-base/src/{power_inhibit.rs, process_title.rs, project_trust_tests.rs, prompt_tests.rs}
// ├── ./crates/jcode-base/src/{provider_catalog.rs, provider_catalog_tests.rs, registry_tests.rs, runtime_memory_log_tests.rs}
// ├── ./crates/jcode-base/src/{scratch_maintenance.rs, session_telemetry.rs, side_panel_tests.rs, sidecar_tests.rs}
// ├── ./crates/jcode-base/src/{skill_overrides.rs, skill_tests.rs, soft_interrupt_store_tests.rs, terminal_launch.rs}
// ├── ./crates/jcode-base/src/{todo_native_tests.rs} ./crates/jcode-base/src/auth/{account_pins_fixture_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename.rs, account_pool_rename_tests.rs, active_method.rs, commands.rs}
// ├── ./crates/jcode-base/src/auth/{credential_sources.rs, env_facts.rs, external_tests.rs, lifecycle_activation.rs}
// ├── ./crates/jcode-base/src/auth/{oauth_refresh_cas_tests.rs, status_cache_tests.rs, test_sandbox.rs, tests.rs}
// ├── ./crates/jcode-base/src/auth/account_store/{tests.rs} ./crates/jcode-base/src/auth/external/{formats.rs}
// ├── ./crates/jcode-base/src/auth/external/{profile_tests.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs, mod.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{claude_login.rs} ./crates/jcode-base/src/auth/oauth_tests/{mod.rs}
// ├── ./crates/jcode-base/src/auth/tests/{login_sources.rs, provider_status.rs}
// ├── ./crates/jcode-base/src/background/{responsiveness_tests.rs} ./crates/jcode-base/src/background/tests/{cancellation.rs}
// ├── ./crates/jcode-base/src/background/tests/{recovery.rs} ./crates/jcode-base/src/browser/{bridge_cli.rs, launch.rs}
// ├── ./crates/jcode-base/src/browser_detect/{resolution.rs} ./crates/jcode-base/src/browser_safari/{tests.rs}
// ├── ./crates/jcode-base/src/browser_tests/{installation.rs, launch.rs, probes.rs}
// ├── ./crates/jcode-base/src/cloud_environment/{tests.rs} ./crates/jcode-base/src/config/{env_overrides.rs, environment.rs}
// ├── ./crates/jcode-base/src/config/{trust_tests.rs} ./crates/jcode-base/src/config/env_overrides/{agents.rs, services.rs}
// ├── ./crates/jcode-base/src/config_tests/{default_provider.rs, display.rs, hooks_and_tools.rs, persistence.rs, reload.rs}
// ├── ./crates/jcode-base/src/external_auth/{rerun_safety_tests.rs}
// ├── ./crates/jcode-base/src/file_history_tests/{permissions.rs} ./crates/jcode-base/src/import/{takeover_tests.rs}
// ├── ./crates/jcode-base/src/jev/{route_resolution.rs, transport_tests.rs} ./crates/jcode-base/src/live_tests/{ledger.rs}
// ├── ./crates/jcode-base/src/live_tests/{roster.rs, tests.rs}
// ├── ./crates/jcode-base/src/mcp/schema_cache/{shared_snapshot_tests.rs} ./crates/jcode-base/src/memory/{extraction_tests.rs}
// ├── ./crates/jcode-base/src/memory/pending/{scoped_tests.rs} ./crates/jcode-base/src/memory_jev/{selection_tests.rs}
// ├── ./crates/jcode-base/src/message/{redaction.rs} ./crates/jcode-base/src/message/tests/{redaction.rs}
// ├── ./crates/jcode-base/src/mobile_runner/{cloud.rs} ./crates/jcode-base/src/mobile_runner_local_tests/{session_actions.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{background_tests.rs, host.rs}
// ├── ./crates/jcode-base/src/model_pricing/{parsing_tests.rs, tests.rs} ./crates/jcode-base/src/model_usage/{tests.rs}
// ├── ./crates/jcode-base/src/opencode_db/{wal_tests.rs} ./crates/jcode-base/src/power_inhibit/{tests.rs}
// ├── ./crates/jcode-base/src/process_memory/{retention.rs} ./crates/jcode-base/src/prompt/{session.rs}
// ├── ./crates/jcode-base/src/prompt_tests/{agents.rs, guidance.rs} ./crates/jcode-base/src/provider/{account_selection.rs}
// ├── ./crates/jcode-base/src/provider/{activation.rs, anthropic.rs, bedrock_placeholder_default_tests.rs, catalog_memo.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_tests.rs, chatgpt_web_tests.rs, completion.rs, openai.rs}
// ├── ./crates/jcode-base/src/provider/{openrouter.rs, pricing.rs, runtime_switch.rs, selection.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{full.rs, profile_tests.rs}
// ├── ./crates/jcode-base/src/provider/chatgpt_web_instance/{chrome.rs, process.rs, session.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_scope_tests.rs, ownership_tests.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{tests.rs} ./crates/jcode-base/src/provider/startup/{bootstrap.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_failover.rs, agent_failover.rs, anthropic_scopes.rs}
// ├── ./crates/jcode-base/src/provider/tests/{billing_failover.rs, billing_siblings.rs, catalog_memo.rs}
// ├── ./crates/jcode-base/src/provider/tests/{catalog_subscription.rs, claude_code.rs, context_budget.rs}
// ├── ./crates/jcode-base/src/provider/tests/{credential_defaults.rs, environment.rs, issue_534_profile_preservation.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution.rs, model_resolution_additional_tests.rs, named_defaults.rs}
// ├── ./crates/jcode-base/src/provider/tests/{route_transitions.rs, startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/provider_activity/{tests.rs}
// ├── ./crates/jcode-base/src/provider_activity_oauth/{tests.rs} ./crates/jcode-base/src/provider_catalog/{key_sources.rs}
// ├── ./crates/jcode-base/src/provider_catalog/{profile_env.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{credentials.rs, login.rs, models.rs}
// ├── ./crates/jcode-base/src/recent_session_index/{resume_tests.rs} ./crates/jcode-base/src/runtime_memory_log/{journal.rs}
// ├── ./crates/jcode-base/src/safety/{tests.rs} ./crates/jcode-base/src/session/{agent_models.rs, clone_policy_tests.rs}
// ├── ./crates/jcode-base/src/session/{creation.rs, message_helpers.rs, metadata_tests.rs, prewarm.rs, reload_handoff.rs}
// ├── ./crates/jcode-base/src/session/crash/{batch_crash_tests.rs}
// ├── ./crates/jcode-base/src/session/crash/batch_crash_tests/{resume.rs} ./crates/jcode-base/src/session_tests/{cases.rs}
// ├── ./crates/jcode-base/src/session_tests/{mod.rs, shared_compaction.rs}
// ├── ./crates/jcode-base/src/session_tests/cases/{journal_compaction.rs} ./crates/jcode-base/src/skill_tests/{plugins.rs}
// ├── ./crates/jcode-base/src/storage/{tests.rs} ./crates/jcode-base/src/subscription_catalog/{runtime_env.rs}
// ├── ./crates/jcode-base/src/todo/{lane_sync_tests.rs} ./crates/jcode-base/src/todo/persistence/{tests.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_response.rs, antigravity.rs, cache_snapshot_tests.rs}
// ├── ./crates/jcode-base/src/usage/{claude_refresh_source_tests.rs, compatible_reports.rs, credential_cache_tests.rs}
// ├── ./crates/jcode-base/src/usage/{flight_tests.rs} ./crates/jcode-base/src/usage/cache/{account_snapshot_tests.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/{tests.rs} ./crates/jcode-base/src/usage/local_activity/{tests.rs}
// ├── ./crates/jcode-base/src/usage/tests/{account_credentials.rs, accounts.rs}
// ├── ./crates/jcode-base/tests/{claude_import_integration.rs, login_qr_integration.rs, mcp_stdio_collision_integration.rs}
// ├── ./crates/jcode-base/tests/{mobile_http_startup_probe.rs, mobile_local_backend_acceptance.rs}
// ├── ./crates/jcode-base/tests/{prompt_guidance_integration.rs} ./crates/jcode-build-meta/src/{lib.rs}
// ├── ./crates/jcode-build-support/src/{launcher.rs, lib.rs, linux_prerelease.rs, overlay_tests.rs, paths.rs, prune.rs}
// ├── ./crates/jcode-build-support/src/{publication.rs, server_smoke.rs, source_state.rs, storage_helpers.rs, store_lock.rs}
// ├── ./crates/jcode-build-support/src/{tests.rs, validation.rs, version_gc.rs}
// ├── ./crates/jcode-build-support/src/publication/tests/{processes.rs} ./crates/jcode-build-support/src/tests/{activation.rs}
// ├── ./crates/jcode-command-risk/src/{model.rs} ./crates/jcode-companion/src/{jarvis_launch.rs, jarvis_target.rs, screen.rs}
// ├── ./crates/jcode-companion/src/{voice.rs} ./crates/jcode-companion/src/lid_override/{backend.rs}
// ├── ./crates/jcode-companion/src/voice/{capture.rs} ./crates/jcode-config-types/src/{claude_code.rs}
// ├── ./crates/jcode-core/src/{env.rs, fs_windows_tests.rs, stdin_detect_tests.rs} ./crates/jcode-desktop-open/src/{lib.rs}
// ├── ./crates/jcode-embedding/src/{tests.rs} ./crates/jcode-embedding/tests/{embed_latency_probe.rs}
// ├── ./crates/jcode-env/src/{tests.rs} ./crates/jcode-harness-api-server/src/{allocator.rs, public_acceptance_tests.rs}
// ├── ./crates/jcode-harness-api-server/src/{translate_tests.rs}
// ├── ./crates/jcode-harness-api-server/src/translate_tests/{local_state.rs, session_list.rs}
// ├── ./crates/jcode-harness-api/examples/{harness_repl.rs} ./crates/jcode-harness-api/src/{sockets.rs, swarm_metadata.rs}
// ├── ./crates/jcode-logging/src/{events.rs, sink.rs, watchdog.rs} ./crates/jcode-logging/tests/{watchdog_idle_probe.rs}
// ├── ./crates/jcode-logging/tests/{watchdog_stall_probe.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{account_binding_tests.rs, account_failover_tests.rs, anthropic_tests.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{catalog.rs, context_window.rs, instance.rs, lib.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{sse_event_processing.rs, tenant_native_tests.rs, transport.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{usage_recording.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/account_failover_tests/{wire.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/anthropic_tests/{accounts.rs, endpoint.rs, stream.rs, thinking.rs}
// ├── ./crates/jcode-provider-anthropic/src/{wedge_fixture_check.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{antigravity_tests.rs, lib.rs, transport.rs}
// ├── ./crates/jcode-provider-antigravity/src/{endpoint_tests.rs, lib.rs} ./crates/jcode-provider-bedrock/src/{catalog.rs}
// ├── ./crates/jcode-provider-bedrock/src/{default_model.rs, lib.rs, request.rs, tests.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{probe.rs, provider.rs, settings_tests.rs, tasks_process_tests.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/process/{launch.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{account_refresh.rs, agent_hook.rs, harness.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/{host_file_rewind.rs, sidecar.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{copilot_tests.rs, enterprise_tests.rs, lifecycle.rs}
// ├── ./crates/jcode-provider-core/src/{auth_mode.rs} ./crates/jcode-provider-cursor-runtime/src/agent_transport/{endpoint.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{cursor_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/wire/{replies.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/{tests.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{live_opencode.rs, live_target.rs}
// ├── ./crates/jcode-provider-doctor/src/{live_provider_probes.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{compatible.rs} ./crates/jcode-provider-env/src/{lib.rs}
// ├── ./crates/jcode-provider-env/src/{tests.rs} ./crates/jcode-provider-gemini-runtime/src/{gemini_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-gemini/src/{onboarding.rs} ./crates/jcode-provider-openai-runtime/src/{account_binding_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{chatgpt_web.rs, lib.rs, openai_credentials_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_prewarm_request.rs, openai_tests.rs, openai_usage_recording.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{provider_setup.rs, response_endpoints.rs, tenant_native_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{tenant_tests.rs, ws_idle_policy.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/chatgpt_web/{network.rs, page.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{reasoning_payloads.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/{tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/tests/{chatgpt_web_live.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{catalog_fetch.rs, model_catalog.rs, openrouter_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_tests_additional_tests.rs, profile_config.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{request_options.rs, runtime_construction.rs, runtime_flags.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_identity.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{effort_requests.rs, profile_detection.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{reasoning_wire.rs}
// ├── ./crates/jcode-provider-openrouter/src/{cache.rs, lib.rs} ./crates/jcode-schema-dialect/src/{quirks.rs}
// ├── ./crates/jcode-sdk/src/{auth.rs, launch.rs, launch_credential_links.rs, launch_tests.rs, shared_ssh_tests.rs}
// ├── ./crates/jcode-sdk/src/{ssh_integration_tests.rs, worktrees.rs} ./crates/jcode-sdk/src/auth/{login.rs, tests.rs}
// ├── ./crates/jcode-sdk/src/auth/tests/{processes.rs} ./crates/jcode-sdk/src/launch/{shared.rs, tests.rs}
// ├── ./crates/jcode-sdk/src/ssh/{options.rs, tests.rs} ./crates/jcode-selfdev-types/src/{lib.rs}
// ├── ./crates/jcode-serverless-tui/src/{billing.rs, cost.rs, history.rs, replacement.rs, sources.rs, transcript.rs}
// ├── ./crates/jcode-serverless/src/bin/{jcode-auth-proxy.rs, jcode-serverless-gateway.rs}
// ├── ./crates/jcode-serverless/src/gateway/{disk.rs, metrics.rs, startup.rs, usage_tests.rs}
// ├── ./crates/jcode-serverless/src/gateway/metrics/{host.rs} ./crates/jcode-setup-hints/src/{cli_launch_hints.rs}
// ├── ./crates/jcode-setup-hints/src/{launch_hotkeys.rs, lib.rs, linux.rs, linux_niri_shortcut_tests.rs, macos_install.rs}
// ├── ./crates/jcode-setup-hints/src/{macos_launcher.rs, macos_terminal.rs, notices.rs, windows_listener.rs, windows_setup.rs}
// ├── ./crates/jcode-setup-hints/src/cli_launch_hints/{tests.rs} ./crates/jcode-setup-hints/src/keymap/{external.rs}
// ├── ./crates/jcode-setup-hints/src/keymap/{macos_hotkeys.rs, mod.rs, terminal.rs}
// ├── ./crates/jcode-setup-hints/src/linux/{compositor.rs, desktop.rs} ./crates/jcode-setup-hints/src/linux_niri/{tests.rs}
// ├── ./crates/jcode-setup-hints/src/setup_hints_tests/{launch_agent.rs} ./crates/jcode-storage/src/{env_file_tests.rs}
// ├── ./crates/jcode-storage/src/{lib.rs, permissions.rs, runtime_dir.rs}
// ├── ./crates/jcode-telemetry-core/examples/{concurrency_probe.rs} ./crates/jcode-telemetry-core/src/concurrency/{tests.rs}
// ├── ./crates/jcode-telemetry-core/src/{consent.rs, lib_project_profile.rs, provenance.rs, state_support.rs}
// ├── ./crates/jcode-telemetry-core/src/tests/{fixtures.rs} ./crates/jcode-telemetry-core/tests/{session_creation_latency.rs}
// ├── ./crates/jcode-terminal-image/src/{display.rs} ./crates/jcode-terminal-image/src/display/{tests.rs}
// ├── ./crates/jcode-terminal-launch/src/{candidates.rs, command.rs, lib.rs, lib_hook_commands.rs, lib_spawn_command.rs}
// ├── ./crates/jcode-terminal-launch/src/lib_tests/{part_01.rs, part_02.rs} ./crates/jcode-terminal-prompt/src/{qr.rs}
// ├── ./crates/jcode-tui-markdown/src/{adapter_parity_tests.rs, latex_dispatch.rs, markdown_latex_image.rs, markdown_links.rs}
// ├── ./crates/jcode-tui-markdown/src/{toolchain_tests.rs} ./crates/jcode-tui-markdown/tests/{latex_deferred_resolution.rs}
// ├── ./crates/jcode-tui-markdown/tests/{latex_draw_path_latency.rs} ./crates/jcode-tui-mermaid/src/{mermaid_cache_render.rs}
// ├── ./crates/jcode-tui-mermaid/src/{mermaid_runtime.rs, mermaid_viewport.rs, protocol.rs}
// ├── ./crates/jcode-tui-style/src/{color.rs} ./crates/jcode-tui-style/src/color/{tests.rs}
// ├── ./crates/jcode-tui-visual-debug/src/{lib.rs} ./crates/jcode-tui/src/tui/app/auth/{activation.rs, auth_copilot_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_stale_tests.rs, muse_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_antigravity_cli.rs, auth_claude_cli.rs, auth_tests.rs, cloud_environment.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands.rs, commands_desktop.rs, commands_git_status.rs, commands_metadata_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review.rs, commands_review_clone_tests.rs, commands_tests.rs, commit_log.rs}
// ├── ./crates/jcode-tui/src/tui/app/{handterm_native_scroll.rs, helpers.rs, helpers_environment.rs, helpers_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, inline_interactive_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{jarvis_listen.rs, jarvis_status.rs, navigation_trace.rs, onboarding_flow.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_repair.rs, productivity.rs, prompt_history_storage_tests.rs, remote_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay.rs, replay_export.rs, replay_export_tests.rs, retained_contract_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{run_shell.rs, shortcut_hints.rs, state_ui_maintenance.rs, state_ui_maintenance_merge.rs}
// ├── ./crates/jcode-tui/src/tui/app/{support.rs, swarm_hint.rs, swarm_panel_key_tests.rs, terminal_setup_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_remote_startup.rs, tui_lifecycle_runtime.rs, tui_lifecycle_runtime_dev.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_panel.rs, tui_state_remote_identity.rs, tui_state_sidebar_usage_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_notify.rs, ui_prefs.rs} ./crates/jcode-tui/src/tui/app/auth_remote/{command.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{tests.rs} ./crates/jcode-tui/src/tui/app/commands/{agents.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{interactive_editor_tests.rs, settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{execution.rs, failure.rs, request.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{destinations.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug/{presentation.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{clipboard.rs, clipboard_helper.rs, git_line_cache.rs, git_watch.rs, launch.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, picker_cache.rs, resume.rs, session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard.rs, inline_tests.rs, shell_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{history_control.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{projects.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{reconnect.rs} ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{runtime_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs} ./crates/jcode-tui/src/tui/app/replay/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, issue_496_input_routing.rs, jump_to_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{keybinding_hot_reload.rs, latex_command.rs, onboarding_flow.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_flow_helpers_01.rs, onboarding_flow_telemetry.rs, onboarding_golden.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_recent_project_tests.rs, onboarding_sim.rs, provider_env.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{release_history.rs, remote_header_hint_facts.rs, rewind_boundaries.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{skill_startup.rs, ssh_remote.rs, state_model_poke_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_live_worker_lane_tests.rs, voice_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{command_dispatch.rs, panel_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{import_recovery.rs, login_choices.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, login_and_usage.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{picker_route_priority.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_01.rs, subscription_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{git_widgets.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs, command_navigation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{wheel_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/{model_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{repository_fixtures.rs, test_environment.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs} ./crates/jcode-tui/src/tui/{cloud_directories_probe_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{cloud_git.rs, cloud_status.rs, connection.rs, dialog_plugin_tests.rs, focus_carryover.rs}
// ├── ./crates/jcode-tui/src/tui/{herdr.rs, info_widget_timeline.rs, jarvis.rs, justrust_status.rs, remote_diff.rs}
// ├── ./crates/jcode-tui/src/tui/{session_facts.rs, session_picker_scope_tests.rs, session_picker_search_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_tests.rs, terminal_events_pty_tests.rs, terminal_modes.rs, theme_detect.rs}
// ├── ./crates/jcode-tui/src/tui/{window_visibility.rs} ./crates/jcode-tui/src/tui/cloud_git/{tests.rs, transport.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{access.rs, benchmark_io.rs, benchmark_matrix.rs, frame.rs, loading_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_metadata.rs, render.rs, search_speed_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/cloud_preview/{projection_tests.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{disk_cache.rs, mobile_inventory.rs, mobile_inventory_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/transcript_search/tests/{selection.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{onboarding.rs, ranking.rs, scrolling.rs}
// ├── ./crates/jcode-tui/src/tui/terminal_events/{background.rs} ./crates/jcode-tui/src/tui/test_harness/{bundle.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{account_router_inventory.rs, header_tests.rs, provider_label.rs, secondary.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_inventory/{location.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/header_tests/{model_and_auth.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{system_message_tests.rs, system_notice.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{cache_equivalence_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{thinking.rs} ./crates/jcode-tui/src/{video_export.rs}
// ├── ./crates/jcode-voice/examples/{voice_recorder.rs, voice_startup_profile.rs}
// ├── ./crates/jcode-voice/src/{command_capture.rs, continuous_tests.rs, dictation.rs, dictation_tests.rs, speech.rs}
// ├── ./crates/jcode-voice/src/{tests.rs, timing.rs} ./crates/jcode-voice/src/continuous/{gate_eval.rs}
// ├── ./crates/jcode-voice/src/continuous/tests/{live.rs} ./crates/jcode-voice/src/dictation/{window.rs}
// ├── ./crates/jcode-voice/src/global/{hotkey.rs, session.rs} ./crates/jcode-voice/src/speech/{http.rs}
// ├── ./crates/jcode-voice/src/speech/http/{tests.rs} ./src/bin/{memory_recall_bench.rs, tui_bench.rs}
// ├── ./src/bin/memory_recall_bench/{embedding_backends.rs} ./src/cli/acp/tests/{session_attach.rs}
// ├── ./src/cli/acp/{wake_relay_tests.rs} ./src/cli/auth_test/{choice.rs, live_verification.rs, report_output.rs}
// ├── ./src/cli/{cloud_env.rs, cloud_move.rs, cloud_replace.rs, cloud_session_ops.rs, dispatch.rs, dispatch_tests.rs}
// ├── ./src/cli/{hot_exec.rs, provider_init.rs, provider_init_tests.rs, startup.rs, terminal.rs, tui_launch.rs}
// ├── ./src/cli/cloud_env/{private_transport.rs, tests.rs} ./src/cli/cloud_managed/{host_prepare.rs, ssh_config.rs, tests.rs}
// ├── ./src/cli/cloud_managed_tests/{shell.rs} ./src/cli/cloud_managed_tests/shell/{published_release.rs}
// ├── ./src/cli/cloud_move/{archive.rs, cli.rs, departure.rs, handoff.rs, machine_facts.rs, repo_snapshot.rs, return_merge.rs}
// ├── ./src/cli/cloud_move/{session_install.rs, transport.rs} ./src/cli/cloud_move/transport/{development_binary.rs}
// ├── ./src/cli/cloud_move/transport/{preflight.rs} ./src/cli/cloud_replace/{tests.rs} ./src/cli/cloud_session_ops/{tests.rs}
// ├── ./src/cli/commands/cloud_sessions/{config.rs, jade_helper.rs, sync.rs} ./src/cli/commands/menubar/{helper_process.rs}
// ├── ./src/cli/commands/menubar/{sandbox.rs} ./src/cli/commands/provider_setup/{tests.rs}
// ├── ./src/cli/commands/{run_mcp_wait.rs, todo_followup.rs} ./src/cli/commands/tests/{auth_test_planning.rs}
// ├── ./src/cli/commands/tests/{auto_poke_followups.rs, fixtures.rs, session_routing.rs}
// ├── ./src/cli/dispatch/{default_launch.rs, provider_commands.rs, server_commands.rs, server_lifecycle.rs}
// ├── ./src/cli/dispatch/{serverless_launch.rs} ./src/cli/dispatch/server_lifecycle/{spawn.rs}
// ├── ./src/cli/dispatch/tests/{server_lifecycle.rs} ./src/cli/hot_exec/{restart.rs} ./src/cli/login/{claude_code_instance.rs}
// ├── ./src/cli/login/{google.rs, tests.rs} ./src/cli/login/google/{client_setup.rs, transactional_tests.rs}
// ├── ./src/cli/login/tests/{claude_code_reuse.rs, muse_login.rs, pending_login.rs}
// ├── ./src/cli/provider_init/{api_key_consent.rs, auto_detection.rs, serverless_gateway.rs}
// ├── ./src/cli/provider_init/tests/{explicit_credentials.rs, external_auth_consent.rs, profile_env.rs, runtime_init.rs}
// ├── ./src/cli/ssh_transport/{options.rs, tests.rs} ./src/cli/ssh_transport/tests/{ssh_command.rs}
// ├── ./src/cli/startup/{provider_runtimes.rs, tests.rs, update_check.rs} ./src/cli/terminal/{session_crash.rs}
// ├── ./src/cli/tui_launch/{cloud_resume.rs} ./tests/auth_login_flow/{test_env.rs} ./tests/e2e/{binary_integration.rs}
// ├── ./tests/e2e/binary_integration/{reload_fallback.rs, selfdev_reload.rs} ./tests/e2e/provider_behavior/{session_resume.rs}
// ├── ./tests/e2e/test_support/{test_env.rs, transport_scenarios.rs} ./tests/{provider_matrix.rs}
// └── ./tests/provider_matrix/{openai_compatible_state_space.rs, profile_fixtures.rs, test_env.rs}
#![deny(unsafe_code)]
//! In-process environment overlay.
//!
//! Rust 2024 marks `std::env::set_var`/`remove_var` unsafe because mutating
//! the process environment can race with concurrent reads (including from
//! foreign code such as libc `getenv`). jcode never mutates the real process
//! environment. Instead, [`set_var`] and [`remove_var`] record values in a
//! global overlay. [`var`], [`var_os`], and [`vars`] read the overlay first and
//! fall back to the real environment. Child processes created through
//! [`command`] / [`tokio_command`] (or passed to [`apply`]) inherit the overlay
//! so subprocess behavior matches the old mutate-the-real-env semantics.

#![allow(clippy::disallowed_methods)]

mod directories;
mod guard;
mod overlay;
mod process;
mod unicode;

pub use directories::{cache_dir, config_dir, data_dir, home_dir};
pub use guard::EnvVarGuard;
pub use overlay::{overlay_entries, remove_var, set_var, var_os, vars_os};
pub use process::{apply, command};
#[cfg(feature = "tokio")]
pub use process::{apply_tokio, tokio_command};
pub use unicode::{var, vars};

#[cfg(test)]
mod tests;
