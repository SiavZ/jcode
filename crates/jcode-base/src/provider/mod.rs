// Purpose: Expose provider contracts and own the per-session runtime slots, catalog memo and session binding.
// Invariants: Keep compatible profiles separate from the standard OpenRouter slot and retain session identity across runtime replacement.
// Outbound module/file tree:
// crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/bedrock_placeholder_default_tests.rs
// ├── crates/jcode-base/src/provider/cache_retention.rs
// ├── crates/jcode-base/src/provider/catalog_generation.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/provider/compaction.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/conversation_lifecycle.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/provider/direct_profile_routes.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/exports.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/fingerprint.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/gemini.rs
// ├── crates/jcode-base/src/provider/image_clamp.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/runtime_catalog.rs
// ├── crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/session_restore.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/state.rs
// ├── crates/jcode-base/src/provider/stream_peek.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/stream_timeout.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/mod.rs
// ├── ./crates/jcode-app-core/examples/{serverless_parity_acceptance.rs} ./crates/jcode-app-core/src/{agent.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests.rs, agent_tests_additional_tests.rs, agent_tests_credential_route_tests.rs}
// ├── ./crates/jcode-app-core/src/{channel.rs, overnight.rs, server.rs, serverless_runtime.rs, serverless_runtime_tests.rs}
// ├── ./crates/jcode-app-core/src/{session_account_routes.rs, session_accounts.rs, session_launch.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor.rs, cache_monitor_tests.rs, compaction.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs, conversation_reset.rs, environment.rs}
// ├── ./crates/jcode-app-core/src/agent/{idle_hibernation.rs, interrupts.rs, messages.rs, model_usage_tests.rs, planning.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting.rs, prompting_recovery_tests.rs, provider.rs, provider_metadata_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{provider_prewarm.rs, response_recovery.rs, retry_rollback_usage_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{serverless_route_safety_tests.rs, session_lease_check.rs, session_restore.rs}
// ├── ./crates/jcode-app-core/src/agent/{startup_accounts.rs, status.rs, stream_lifecycle.rs, stream_request_preparation.rs}
// ├── ./crates/jcode-app-core/src/agent/{streaming.rs, swarm_reminder_tests.rs, tool_handoff_contract_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_announcements.rs, turn_history.rs, turn_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_network_recovery_blocking.rs, turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/compaction/{image_recovery_tests.rs, recovery.rs}
// ├── ./crates/jcode-app-core/src/agent/messages/{attempt_usage.rs} ./crates/jcode-app-core/src/agent/provider/{accounts.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{malformed_tool_call_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs} ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{receive.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs, receive.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, cache_session_affinity.rs, checkpoint_input.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{compile_remote.rs, concurrency.rs, concurrency_construction.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{deferred_tools.rs, desktop_selfdev.rs, mcp_remote_cache.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{native_agent_route.rs, network_disconnect_recovery.rs, retention_readiness.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{rewind.rs, sdk_prompt_tests.rs, session_accounts.rs, soft_interrupt_images.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{system_prompt_reminder.rs, tool_streaming.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{api_routes.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/ambient/{runner_delivery.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_tests.rs} ./crates/jcode-app-core/src/channel/{discord.rs, telegram.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{delivery.rs} ./crates/jcode-app-core/src/network_retry/{classification.rs}
// ├── ./crates/jcode-app-core/src/notifications/{dispatch.rs} ./crates/jcode-app-core/src/server/account_startup/{capture.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{identity.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, account_switch.rs, background_notification_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{background_wake_tests.rs, checkpoint_tool_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_metadata_tests.rs, client_actions_part_01_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs, client_actions_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_04_tests.rs, client_actions_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_checkpoint.rs, client_checkpoint_tests.rs, client_comm_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_completion.rs, client_disconnect_grace_tests.rs, client_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_catalog_dedup_tests.rs, client_lifecycle_catalog_retry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_lifecycle_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_03_tests.rs, client_lifecycle_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_lifecycle_wake_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lightweight_control.rs, client_response_capability_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_registry_tests.rs, client_session.rs, client_session_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state.rs, client_state_tests.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{credential_watch.rs, debug_ambient.rs, debug_model_choice.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_memory_efficiency_tests.rs, debug_session_admin.rs}
// ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, headless.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_live_turn_tests.rs, headless_recovery.rs, headless_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{history_provider_label.rs, history_provider_tests.rs, idle_hibernation.rs}
// ├── ./crates/jcode-app-core/src/server/{initialization.rs, instance.rs, lightweight_member.rs, live_context_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{live_wake_tests.rs, mobile_local.rs, mobile_local_tests.rs, model_refresh.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control.rs, provider_control_busy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_replacement.rs, provider_control_tests.rs, queue_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime.rs, runtime_ssh_loops_tests.rs, runtime_upgrade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_accounts_tests.rs, session_manager_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot_clone_tests.rs, startup_tests.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_failover.rs, turn_failover_instance_tests.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_race_tests.rs, usage_limit_resume_restore_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{agent_task.rs, control_requests.rs, sdk_callbacks.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{stream_coalescing.rs, system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{clear.rs, restore.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, readiness.rs, reload_signals.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{working_dir.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs, multiple_live_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{catalog.rs, history.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{spawn.rs}
// ├── ./crates/jcode-app-core/src/server/credential_watch/{tests.rs} ./crates/jcode-app-core/src/server/debug/{connection.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/headless/{worker_model.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{accounts.rs, auth_change.rs, catalog_activity.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{deferred_operations.rs, routes.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, account_switch.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{auth_selection.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{dispatch.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/state/{control.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{tickets.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{completion.rs, exact_route.rs, exec_worker_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{gateway_provider.rs, handoff_tests.rs, inference.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{inference_routing_tests.rs, live_relay.rs, routing_catalog.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{worker_callback_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/conversation/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exec_worker/{drain_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/inference/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/routing_catalog/{refresh.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{byok.rs, conversation_part_01.rs, native_transport.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{route_restore_tests.rs, swarm.rs, swarm_part_01.rs, swarm_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{worker_inference.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/byok/{completion.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm/{registry.rs, status.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs, migrate_pin_identity_tests.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{compaction.rs, compaction_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate_tests.rs, creation_policy_tests.rs, mod.rs, remote_exec.rs}
// ├── ./crates/jcode-app-core/src/tool/{session_http.rs, skill_generation_tests.rs, tests_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{end_to_end.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{guard_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{delivery_tests.rs, inference.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/delivery_tests/{callbacks.rs}
// ├── ./crates/jcode-base/src/auth/account_pool/{routes.rs} ./crates/jcode-base/src/auth/{api_key_login.rs, lifecycle.rs}
// ├── ./crates/jcode-base/src/auth/{provider_keys_1_tests.rs, test_sandbox.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle/{preferences.rs, selection.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{claude_login.rs, claude_profile.rs, claude_tokens.rs, openai_login_helpers.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{openai_tokens.rs} ./crates/jcode-base/src/auth/oauth_tests/{request_helpers.rs}
// ├── ./crates/jcode-base/src/{bus.rs, compaction.rs, compaction_native_usage_tests.rs, compaction_tests.rs}
// ├── ./crates/jcode-base/src/{compaction_transfer.rs, gmail.rs, google_calendar.rs, lib.rs, sidecar_part_01_tests.rs}
// ├── ./crates/jcode-base/src/{sidecar_part_02_tests.rs} ./crates/jcode-base/src/compaction/{background.rs, strategy.rs}
// ├── ./crates/jcode-base/src/compaction/{summary_generation.rs} ./crates/jcode-base/src/memory/{extraction_tests.rs}
// ├── ./crates/jcode-base/src/message/{tests.rs} ./crates/jcode-base/src/provider/{accessors.rs, account_failover.rs}
// ├── ./crates/jcode-base/src/provider/{account_selection.rs, auth_change.rs, bedrock_placeholder_default_tests.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_memo.rs, catalog_refresh.rs, catalog_routes_claude_code.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_tests.rs, chatgpt_web_tests.rs, compaction.rs, completion.rs}
// ├── ./crates/jcode-base/src/provider/{config_default.rs, conversation_lifecycle.rs, credit_failover.rs, dispatch.rs}
// ├── ./crates/jcode-base/src/provider/{dispatch_estimation_tests.rs, external.rs, failover.rs, fork.rs, jcode.rs}
// ├── ./crates/jcode-base/src/provider/{multi_provider.rs, profile_switch.rs, provider_impl.rs, registry.rs, request.rs}
// ├── ./crates/jcode-base/src/provider/{route_switch.rs, runtime_catalog.rs, runtime_features.rs, runtime_identity.rs}
// ├── ./crates/jcode-base/src/provider/{runtime_options.rs, runtime_switch.rs, selection.rs, session_restore.rs, startup.rs}
// ├── ./crates/jcode-base/src/provider/{startup_account_pins.rs, state.rs, stream_start.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{full.rs, native.rs, openrouter.rs}
// ├── ./crates/jcode-base/src/provider/multi_provider/{pool.rs, retry.rs}
// ├── ./crates/jcode-base/src/provider/selection/{session.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, refresh.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_failover.rs, account_failover_api_pin.rs, account_pins.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_routing_pool.rs, agent_failover.rs, agent_pool_priority.rs}
// ├── ./crates/jcode-base/src/provider/tests/{auth_refresh.rs, billing_failover.rs, billing_siblings.rs, catalog_discovery.rs}
// ├── ./crates/jcode-base/src/provider/tests/{catalog_memo.rs, claude_code.rs, compatible_identity.rs, context_budget.rs}
// ├── ./crates/jcode-base/src/provider/tests/{credential_defaults.rs, external_auth_refresh.rs, fallback_failover.rs}
// ├── ./crates/jcode-base/src/provider/tests/{fork_identity.rs, issue_534_profile_preservation.rs, model_resolution.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution_additional_tests.rs, named_defaults.rs, openai_credentials.rs}
// ├── ./crates/jcode-base/src/provider/tests/{pool_billing.rs, pool_targets.rs, profile_catalog.rs, profile_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{resolution_cases_1_tests.rs, route_identity.rs, route_transitions.rs}
// ├── ./crates/jcode-base/src/provider/tests/{runtime_delegation.rs, saved_account_selection.rs, session_binding.rs}
// ├── ./crates/jcode-base/src/provider/tests/{startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/sidecar/{client.rs}
// ├── ./crates/jcode-base/src/sidecar/{response_helpers.rs, transport.rs}
// ├── ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs, live_provider_probes.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/{tests.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{rejection.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{antigravity.rs, claude.rs, compatible.rs, native.rs, stream.rs}
// ├── ./crates/jcode-provider-doctor/src/live_provider_probes/{tools.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{antigravity.rs, claude.rs, generic.rs, providers.rs, wiring.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_http.rs, openai_ws_connect.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{web_catalog_notification.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{model_capabilities.rs, openrouter_provider_impl.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/{attempt.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{context_limits.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth.rs, auth_claude_cli.rs, cache_baseline.rs, cache_misses.rs, cache_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands.rs, commands_compact_tests.rs, commands_overnight.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review_clone_tests.rs, completion_models.rs, inline_interactive.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_catalog_validation.rs, inline_interactive_model_options_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_picker.rs, inline_interactive_placeholder_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_tests.rs, onboarding_serverless_part_01.rs, pending_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prelude.rs, remote_header_hint.rs, remote_stall_guard_tests.rs, remote_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{runtime_types.rs, session_fields.rs, turn_fields.rs, window_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{activation.rs, auth_copilot.rs, auth_copilot_tests.rs, compatible_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{grok_build.rs, jcode_account.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{agent_routes.rs, cache_signature.rs, catalog_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{diagnostics.rs, effort.rs, effort_step.rs, entries.rs, helpers.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{model_choice.rs, picker_cache.rs, provider_scopes.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{remote_catalog.rs, route_load.rs, route_matching.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/helpers/{tests.rs} ./crates/jcode-tui/src/tui/app/local/{events.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{catalog.rs, errors.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{watchdog.rs} ./crates/jcode-tui/src/tui/app/serverless_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_retention_routes.rs, chatgpt_web_efforts.rs, kv_cache_provider_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{local_account_route_pins.rs, model_picker_startup_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_quality_first_fixture.rs, remote_events_reload_04.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes.rs, remote_failover_routes_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{retained_cache_warning_tests.rs, rewind_recovery.rs, ssh_remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{guardrail_reroute.rs, login_and_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{detailed_catalog.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{picker_catalog_updates.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{catalog_refresh.rs, part_01.rs, picker_effort_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{provider_route_picker_tests.rs, speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{subscription_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{out_of_credit_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_02/{failover_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/{app_helpers_01.rs, app_kv_cache_summary.rs, backend_tests.rs, status_rows.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{controls.rs} ./crates/jcode-tui/src/tui/ui_header/{header_tests.rs, persistent.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{secondary.rs} ./src/bin/tui_bench/{tui_state.rs}
// ├── ./src/cli/acp/tests/{model_catalog.rs} ./src/cli/{args.rs, commands_json_output.rs, commands_tests.rs, dispatch.rs}
// ├── ./src/cli/{provider_init.rs} ./src/cli/auth_test/{choice.rs, context_audit.rs} ./src/cli/commands/{run_agent.rs}
// ├── ./src/cli/commands/{run_ndjson.rs, run_output.rs} ./src/cli/commands/tests/{provider_listing.rs}
// ├── ./src/cli/dispatch/{default_launch.rs} ./src/cli/login/{after_login.rs, vendor_flows.rs}
// ├── ./src/cli/login/scriptable/{complete_device.rs, start.rs} ./src/cli/provider_init/{api_key_consent.rs}
// ├── ./src/cli/provider_init/{auto_detection.rs, login_bootstrap.rs, serverless_gateway.rs}
// └── ./src/cli/startup/{provider_runtimes.rs}
mod accessors;
pub(crate) mod account_failover;
mod account_selection;
pub mod activation;
pub mod anthropic;
pub mod antigravity;
pub mod bedrock;
pub(crate) mod catalog_generation;
mod catalog_memo;
mod catalog_refresh;
mod catalog_routes;
pub use catalog_memo::bump_catalog_generation;
use catalog_memo::{RoutesMemoEntry, catalog_generation, next_catalog_scope};
pub mod catalog_scheduler;
pub mod chatgpt_web;
pub mod chatgpt_web_instance;
mod conversation_lifecycle;
pub mod copilot;
mod credit_failover;
pub mod cursor;
mod dispatch;
pub mod external;
mod failover;
mod fingerprint;
pub mod gemini;
pub(crate) mod image_clamp;
pub mod jcode;
mod model_picker_routes;
pub use model_picker_routes::extend_model_picker_routes;
mod model_reasoning;
pub mod models;
pub use model_reasoning::{
    model_route_reasoning_efforts, named_profile_reasoning_efforts,
    route_supports_reasoning_effort, saved_default_reasoning_effort,
};
mod multi_provider;
pub mod openai;
pub mod openai_request;
pub mod openrouter;
pub mod pricing;
mod registry;
mod route_builders;
mod routing;
mod selection;
mod startup;
pub mod startup_account_pins;
mod state;
mod stream_peek;
mod stream_start;
mod stream_timeout;

use crate::auth;
use crate::message::{Message, ToolDefinition};
use account_failover::{active_account_label_for_provider, maybe_annotate_limit_summary};
use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
#[cfg(test)]
use jcode_provider_core::FailoverDecision;
use registry::ProviderRegistry;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Instant;

pub use account_failover::{
    claude_code_failover_instances, claude_code_failover_route, has_alternate_account_in_pool,
    has_eligible_alternate_account, window_allows_automatic_switch,
};
mod exports;
pub use exports::*;
pub(crate) use routing::{
    anthropic_api_key_route_availability, anthropic_oauth_route_availability,
};

mod auth_change;
mod compaction;
mod completion;
mod config_default;
mod fork;
mod profile_switch;
mod provider_defaults;
mod provider_impl;
mod request;
mod route_switch;
mod runtime_catalog;
mod runtime_features;
mod runtime_identity;
mod runtime_options;
mod runtime_switch;

use provider_defaults::*;
pub use provider_defaults::{active_provider_fork, request_compression_mode, set_active_provider};
pub(crate) use provider_defaults::{jcode_subscription_model_prefix, new_bedrock_provider};

/// Provider-agnostic streaming idle-timeout budgets. See
/// [`stream_timeout`] for the base budget and the reasoning-effort scaling that
/// keeps long silent thinks from looking like dead connections (issue #434).
pub use stream_timeout::{
    MAX_STREAM_IDLE_TIMEOUT_MULTIPLIER, max_stream_idle_timeout, stream_idle_timeout,
    stream_idle_timeout_for_effort, stream_idle_timeout_multiplier_for_effort,
};

pub use accessors::stores_reasoning_content_for_context;

#[path = "direct_profile_routes.rs"]
mod direct_profile_routes;
use self::dispatch::CompletionMode;
#[cfg(test)]
pub(crate) use direct_profile_routes::OPENAI_COMPATIBLE_PROFILE_CATALOG_SOFT_REFRESH_SECS;
pub(crate) use direct_profile_routes::cached_live_models_for_openai_compatible_profile;
#[cfg(test)]
use direct_profile_routes::openai_compatible_profile_catalog_cache_is_stale;
use direct_profile_routes::{
    configured_standard_openrouter_profile_routes, direct_openai_compatible_profile_routes,
    standard_openrouter_profile_configured,
};

mod session_restore;
pub use self::selection::DefaultModelSelection;
use self::selection::{ActiveProvider, ProviderAvailability};
use self::state::ProviderState;
pub use self::state::{ProviderModelSelectionSource, ProviderRuntimeState, ProviderStateEvent};
pub use session_restore::*;

pub(crate) const GROK_BUILD_PROFILE_ID: &str = "grok-build";

/// MultiProvider wraps multiple providers and allows seamless model switching
pub struct MultiProvider {
    /// Direct Anthropic API provider (no Python dependency)
    anthropic: RwLock<Option<Arc<dyn Provider>>>,
    openai: RwLock<Option<Arc<dyn Provider>>>,
    /// GitHub Copilot API provider (direct API, hot-swappable after login).
    /// Held as `dyn Provider`: the concrete runtime lives downstream in
    /// `jcode-provider-copilot-runtime` and is instantiated through
    /// `external::instantiate_external_provider`.
    copilot_api: RwLock<Option<Arc<dyn Provider>>>,
    /// Antigravity provider (direct HTTPS, hot-swappable after login). Held as
    /// `dyn Provider`: the concrete runtime lives downstream in
    /// `jcode-provider-antigravity-runtime` and is instantiated through
    /// `external::instantiate_external_provider`.
    antigravity: RwLock<Option<Arc<dyn Provider>>>,
    /// Gemini provider (hot-swappable after login). Held as `dyn Provider`:
    /// the concrete runtime lives downstream in `jcode-provider-gemini-runtime`
    /// and is instantiated through `external::instantiate_external_provider`.
    gemini: RwLock<Option<Arc<dyn Provider>>>,
    /// Cursor provider (native/direct API, hot-swappable after login). Held as
    /// `dyn Provider`: the concrete runtime lives downstream in
    /// `jcode-provider-cursor-runtime` and is instantiated through
    /// `external::instantiate_external_provider`.
    cursor: RwLock<Option<Arc<dyn Provider>>>,
    /// Claude Code CLI runtime (Claude through the official `claude` binary).
    /// Present when the configured binary exists. Held as `dyn Provider`: the
    /// runtime lives downstream in `jcode-provider-claude-code-runtime`.
    claude_code: RwLock<Option<Arc<dyn Provider>>>,
    /// AWS Bedrock provider (native Converse/ConverseStream, IAM/SigV4)
    bedrock: RwLock<Option<Arc<bedrock::BedrockProvider>>>,
    /// OpenRouter API provider
    openrouter: RwLock<Option<Arc<dyn Provider>>>,
    /// Direct OpenAI-compatible runtimes keyed by profile id.
    ///
    /// These use the same wire protocol implementation as OpenRouter, but must
    /// not occupy the real OpenRouter slot. Keeping them separate prevents a
    /// compatible endpoint selection from corrupting later OpenRouter model
    /// switches, catalog display, or auth refresh handling.
    openai_compatible_profiles: RwLock<HashMap<String, Arc<dyn Provider>>>,
    active_openai_compatible_profile: RwLock<Option<String>>,
    /// Stable application session identity, retained across runtime replacement.
    session_id: RwLock<Option<String>>,
    active: RwLock<ActiveProvider>,
    /// Notifications generated during provider/account auto-selection.
    /// The TUI should drain and display these on session start.
    startup_notices: RwLock<Vec<String>>,
    /// CLI/environment selection to use when creating fresh sessions. This is
    /// only an initial preference and never restricts later model switches.
    initial_provider: Option<ActiveProvider>,
    /// Short-TTL memo for the full route-catalog build.
    ///
    /// Building the catalog is expensive (per-route pricing lookups, endpoint
    /// cache reads, credential probes) and the shared server rebuilds it for
    /// every connection whenever a `ModelsUpdated` bus event fans out. During
    /// a burst of client spawns that multiplied into hundreds of builds within
    /// a couple of seconds, saturating every core. The memo collapses those
    /// into one build per TTL window; auth/model changes invalidate it
    /// explicitly so pickers never see stale routes after a switch.
    /// Unique configuration lineage, preserved only by equivalent forks.
    catalog_scope: u64,
    routes_memo: Mutex<Option<Arc<RoutesMemoEntry>>>,
    /// Number of model-catalog prefetches launched by the latest auth refresh.
    /// Shared by forks so the server can wait for real work rather than sleeping
    /// through a fixed quiet period after login.
    post_auth_refreshes_pending: Arc<std::sync::atomic::AtomicUsize>,
    /// Same-provider account failover state of this session: the per-session
    /// toggle and the preferred ("home") pin to return to after a move.
    account_failover: account_failover::SessionAccountFailover,
}

mod cache_retention;
pub use cache_retention::{
    cache_ttl_for_provider, cache_ttl_for_provider_model, cache_ttl_is_estimate,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "bedrock_placeholder_default_tests.rs"]
mod bedrock_placeholder_default_tests;
