// Purpose: Expose shared logging, rotation and thread-local context to base consumers.
// Invariants: Use the same logging state across callers through the workspace logging crate.
// Outbound module/file tree:
// crates/jcode-base/src/logging.rs
// └── crates/jcode-logging/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/logging.rs
// ├── ./crates/jcode-app-core/src/{agent.rs, channel.rs, mobile_push.rs, mobile_push_summary.rs, notifications.rs}
// ├── ./crates/jcode-app-core/src/{overnight.rs, perf.rs, serverless_client.rs, serverless_client_helpers_02.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime.rs, serverless_todos.rs, session_accounts.rs, session_env.rs}
// ├── ./crates/jcode-app-core/src/{session_launch.rs, session_window.rs, startup_profile.rs, stream_batching.rs}
// ├── ./crates/jcode-app-core/src/{turn_cancel_registry.rs, update.rs, update_dev_guard.rs, update_rate_limit.rs}
// ├── ./crates/jcode-app-core/src/{update_stable.rs, update_termux.rs} ./crates/jcode-app-core/src/agent/{cache_monitor.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction.rs, construction.rs, conversation_reset.rs, environment.rs}
// ├── ./crates/jcode-app-core/src/agent/{history_state.rs, interrupts.rs, lifecycle.rs, messages.rs, planning.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting.rs, provider.rs, response_recovery.rs, session_memory_extraction.rs}
// ├── ./crates/jcode-app-core/src/agent/{session_restore.rs, startup_accounts.rs, status.rs, stream_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/agent/{stream_request_preparation.rs, tool_history.rs, tool_unlock.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_announcements.rs, turn_history.rs, turn_loop_policy.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_network_recovery_blocking.rs, turn_network_recovery_mpsc.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/compaction/{image_recovery.rs, recovery.rs}
// ├── ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs} ./crates/jcode-app-core/src/agent/provider/{accounts.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs, settings.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{continuation.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs, session_options.rs, tool_definitions.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs, events.rs, receive.rs, response.rs, tool_round.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{display.rs, driver.rs, receive.rs, response.rs, tool_round.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/ambient/{directives.rs}
// ├── ./crates/jcode-app-core/src/ambient/{persistence.rs, runner.rs, runner_delivery.rs, scheduler.rs, workflow_mirror.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{delivery.rs, payload.rs} ./crates/jcode-app-core/src/overnight/{manifest.rs}
// ├── ./crates/jcode-app-core/src/overnight/{supervisor.rs} ./crates/jcode-app-core/src/perf/{platform.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_control.rs, account_switch.rs, account_usage.rs}
// ├── ./crates/jcode-app-core/src/server/{assignment_targets.rs, background_progress.rs, background_tasks.rs}
// ├── ./crates/jcode-app-core/src/server/{background_wake.rs, bus_monitor.rs, client_checkpoint.rs, client_comm_channels.rs}
// ├── ./crates/jcode-app-core/src/server/{client_comm_message.rs, client_compaction.rs, client_completion.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_cleanup.rs, client_event_control.rs, client_input_shell.rs}
// ├── ./crates/jcode-app-core/src/server/{client_interrupt.rs, client_lifecycle.rs, client_lifecycle_admission.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_controls.rs, client_lifecycle_disconnect.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_events.rs, client_lifecycle_logging.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_provider.rs, client_lifecycle_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_startup.rs, client_lifecycle_subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_swarm_work.rs, client_lifecycle_turns.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lightweight_control.rs, client_memory_extraction.rs, client_notify.rs}
// ├── ./crates/jcode-app-core/src/server/{client_processing.rs, client_resume_all.rs, client_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_session_mcp.rs, client_session_rename.rs, client_settings.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state.rs, client_transfer.rs, client_turn_controls.rs, client_turn_runner.rs}
// ├── ./crates/jcode-app-core/src/server/{client_writer.rs, comm_control.rs, comm_control_assigned.rs, comm_session_stop.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync.rs, credential_watch.rs, cycle_model.rs, daemon.rs, durable_state.rs}
// ├── ./crates/jcode-app-core/src/server/{file_activity.rs, headless.rs, headless_recovery.rs, history_paging.rs}
// ├── ./crates/jcode-app-core/src/server/{history_timing.rs, idle_hibernation.rs, initialization.rs, jade_relay.rs}
// ├── ./crates/jcode-app-core/src/server/{lane_dispatch.rs, lifecycle.rs, lightweight_member.rs, lightweight_work.rs}
// ├── ./crates/jcode-app-core/src/server/{live_status.rs, live_turn.rs, maintenance.rs, memory_monitor.rs, model_refresh.rs}
// ├── ./crates/jcode-app-core/src/server/{power_activity.rs, premium_mode_control.rs, provider_control.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_model_events.rs, recovered_assignment.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_exec_target.rs, reload_handoff.rs, reload_recovery.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_recovery_shutdown.rs, reload_recovery_turns.rs, reload_shutdown.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_snapshots.rs, reload_state.rs, reload_trace.rs, request_watchdog.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime.rs, runtime_mcp.rs, runtime_ssh_host.rs, runtime_ssh_loops.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_sessions.rs, runtime_upgrade.rs, server_name_config.rs}
// ├── ./crates/jcode-app-core/src/server/{session_lifecycle.rs, session_manager.rs, socket.rs, socket_start.rs}
// ├── ./crates/jcode-app-core/src/server/{spawn_model_selection.rs, state.rs, subscribe_working_dir.rs, swarm.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_agent_policy.rs, swarm_event_history.rs, swarm_labels.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_mutation_state.rs, swarm_persistence.rs, swarm_persistence_member.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_status.rs, swarm_todo_link.rs, swarm_turn_cancel.rs, swarm_watchdog.rs}
// ├── ./crates/jcode-app-core/src/server/{t3_thread_post.rs, turn_failover.rs, turn_failover_helpers_01.rs, turn_stop_log.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_state.rs, util.rs, worker_reaper.rs, worker_revive.rs}
// ├── ./crates/jcode-app-core/src/server/account_usage/{runtime_reply.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, reload_request.rs, restore.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{catalog.rs, history.rs, history_window.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/comm_await/{watcher.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{plan_changes.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{spawn.rs, visible.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer/{commands.rs}
// ├── ./crates/jcode-app-core/src/server/headless/{worker_model.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{launcher.rs, listener.rs, startup.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{eligibility.rs, execution.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{accounts.rs, auth_change.rs, deferred_operations.rs, routes.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{settings.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_host/{files.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/state/{control.rs, interrupts.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{inline.rs, restart_notice.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence/{recovery.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{driver.rs, tickets.rs, turn.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{cancellation.rs, completion.rs, credential_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{gateway_provider.rs, handoff.rs, interactive.rs, interleaves.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{live_relay.rs, routing_catalog.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/live_relay/{progress.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{gateway_process.rs, routing.rs, swarm.rs, swarm_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm/{status.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{pin_updates.rs} ./crates/jcode-app-core/src/tool/{agentgrep.rs}
// ├── ./crates/jcode-app-core/src/tool/{bash_destructive_gate.rs, bash_environment.rs, batch.rs, client_approval.rs}
// ├── ./crates/jcode-app-core/src/tool/{codemode.rs, conversation_search.rs, debug_socket.rs, edit_stats.rs, goal.rs}
// ├── ./crates/jcode-app-core/src/tool/{jcode_docs.rs, memory.rs, plugin_mcp_refresh.rs, read.rs, registry_builtins.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_dispatch.rs, registry_mcp.rs, registry_output.rs, remote_exec.rs}
// ├── ./crates/jcode-app-core/src/tool/{remote_exec_helpers_01.rs, session_http.rs, session_search_index.rs, side_panel.rs}
// ├── ./crates/jcode-app-core/src/tool/{skill.rs, skill_generation.rs, swarm_model_schema.rs, todo.rs}
// ├── ./crates/jcode-app-core/src/tool/bg/{actions.rs} ./crates/jcode-app-core/src/tool/communicate/{transport.rs}
// ├── ./crates/jcode-app-core/src/tool/mcp/{connections.rs, dispatch.rs} ./crates/jcode-app-core/src/tool/policy/{sandbox.rs}
// ├── ./crates/jcode-app-core/src/tool/registry_mcp/{readiness.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{connection.rs, dispatch.rs, worker.rs, worker_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_reload.rs, launch.rs, mod.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{execution.rs, external.rs, local.rs}
// ├── ./crates/jcode-app-core/src/tool/todo/{execution.rs} ./crates/jcode-app-core/src/update/{checks.rs, install.rs}
// ├── ./crates/jcode-base/src/account_login/{local_identity.rs} ./crates/jcode-base/src/{agent_def.rs, agent_profile_tools.rs}
// ├── ./crates/jcode-base/src/{applets.rs, background.rs, browser.rs, browser_chromium_diag.rs, browser_native_host.rs}
// ├── ./crates/jcode-base/src/{browser_session.rs, browser_update.rs, cache_invalidation.rs, client_focus.rs, embedding.rs}
// ├── ./crates/jcode-base/src/{embedding_backend.rs, embedding_stub.rs, file_history_link_count.rs, file_history_load.rs}
// ├── ./crates/jcode-base/src/{hooks.rs, import.rs, inherited_children.rs, lib.rs, memory.rs, memory_agent.rs, memory_jev.rs}
// ├── ./crates/jcode-base/src/{memory_judge_metrics.rs, memory_log.rs, memory_rerank.rs, mobile_runner.rs}
// ├── ./crates/jcode-base/src/{mobile_runner_local.rs, mobile_runner_process.rs, mobile_sync.rs, mobile_sync_helpers_01.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_thumbnail_cache.rs, model_pricing.rs, model_usage.rs, platform.rs}
// ├── ./crates/jcode-base/src/{power_inhibit.rs, process_memory.rs, project_trust.rs, provider_activity.rs}
// ├── ./crates/jcode-base/src/{provider_activity_oauth.rs, recent_session_index.rs, safety.rs, scratch_maintenance.rs}
// ├── ./crates/jcode-base/src/{session_telemetry.rs, skill.rs, soft_interrupt_store.rs, storage.rs, subscription_notice.rs}
// ├── ./crates/jcode-base/src/{telegram.rs, terminal_launch.rs, todo.rs} ./crates/jcode-base/src/auth/{account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename.rs, claude_cli_completion.rs, claude_credential_source.rs, codex.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_protocol.rs, credential_sources.rs, lifecycle_activation.rs, login_ui.rs}
// ├── ./crates/jcode-base/src/auth/{status_cache.rs, status_lookup.rs, validation.rs}
// ├── ./crates/jcode-base/src/auth/account_store/{display.rs, labels.rs} ./crates/jcode-base/src/auth/claude/{accounts.rs}
// ├── ./crates/jcode-base/src/auth/claude/{external.rs} ./crates/jcode-base/src/auth/oauth/{claude_tokens.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{openai_login_helpers.rs, openai_tokens.rs}
// ├── ./crates/jcode-base/src/auth/status_cache/{invalidation.rs} ./crates/jcode-base/src/auth/transfer/{files.rs}
// ├── ./crates/jcode-base/src/background/{adoption.rs, cancellation.rs, elapsed_review.rs, handoff.rs, reconciliation.rs}
// ├── ./crates/jcode-base/src/background/{registration.rs, reload.rs, status.rs}
// ├── ./crates/jcode-base/src/browser/{bridge_cli.rs, readiness.rs} ./crates/jcode-base/src/bus/{models_updated.rs}
// ├── ./crates/jcode-base/src/cloud_environment/{private_files.rs} ./crates/jcode-base/src/compaction/{accounting.rs}
// ├── ./crates/jcode-base/src/compaction/{background.rs, recovery.rs, strategy.rs, summary_generation.rs}
// ├── ./crates/jcode-base/src/config/{cache.rs, config_file.rs, config_hotkeys.rs, config_migrations.rs}
// ├── ./crates/jcode-base/src/config/{config_preferences.rs, config_trust.rs}
// ├── ./crates/jcode-base/src/external_auth/{import.rs} ./crates/jcode-base/src/file_history/{transactions.rs}
// ├── ./crates/jcode-base/src/gateway/{authority.rs, config.rs, control.rs, http.rs, relay.rs}
// ├── ./crates/jcode-base/src/gmail/{messages.rs} ./crates/jcode-base/src/hooks/{dispatch.rs, feedback.rs, gate_verdict.rs}
// ├── ./crates/jcode-base/src/hooks/{plugin_hooks.rs} ./crates/jcode-base/src/hooks/plugin_hooks/{observers.rs}
// ├── ./crates/jcode-base/src/import/{claude.rs, discovery.rs, history.rs} ./crates/jcode-base/src/jev/{transport.rs}
// ├── ./crates/jcode-base/src/mcp/{client.rs, oauth.rs, plugin_source.rs, pool.rs, project_approval.rs, protocol.rs}
// ├── ./crates/jcode-base/src/mcp/{remote.rs, schema_cache.rs, trust.rs} ./crates/jcode-base/src/mcp/client/{channel.rs}
// ├── ./crates/jcode-base/src/mcp/client/{stdio.rs} ./crates/jcode-base/src/mcp/manager/{connect.rs, tools.rs}
// ├── ./crates/jcode-base/src/mcp/oauth/{login.rs} ./crates/jcode-base/src/mcp/pool/{sessions.rs}
// ├── ./crates/jcode-base/src/mcp/protocol/{config.rs, load.rs, sources.rs} ./crates/jcode-base/src/mcp/remote/{connection.rs}
// ├── ./crates/jcode-base/src/mcp/remote/{sse.rs} ./crates/jcode-base/src/memory/{activity.rs, extraction.rs, graph_store.rs}
// ├── ./crates/jcode-base/src/memory/{pending.rs, retrieval.rs, similarity.rs} ./crates/jcode-base/src/message/{images.rs}
// ├── ./crates/jcode-base/src/message/{redaction.rs} ./crates/jcode-base/src/mobile_runner/{cloud.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{auto_enable.rs, background.rs, host.rs, state.rs, thumbnail.rs, tools.rs}
// ├── ./crates/jcode-base/src/plugin/{activation.rs} ./crates/jcode-base/src/process_memory/{allocator.rs, retention.rs}
// ├── ./crates/jcode-base/src/provider/{accessors.rs, account_selection.rs, activation.rs, antigravity.rs, auth_change.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_memo.rs, catalog_refresh.rs, catalog_scheduler.rs, chatgpt_web.rs}
// ├── ./crates/jcode-base/src/provider/{chatgpt_web_instance.rs, completion.rs, credit_failover.rs, external.rs, fork.rs}
// ├── ./crates/jcode-base/src/provider/{model_provider_availability.rs, multi_provider.rs, openai.rs, openai_request.rs}
// ├── ./crates/jcode-base/src/provider/{openrouter.rs, session_restore.rs, stream_start.rs}
// ├── ./crates/jcode-base/src/provider/account_failover/{exhaustion.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{full.rs, picker.rs}
// ├── ./crates/jcode-base/src/provider/chatgpt_web_instance/{process.rs, session.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_store.rs, catalog_updates.rs, model_catalog_state.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, refresh.rs}
// ├── ./crates/jcode-base/src/provider_catalog/{key_sources.rs, profile_env.rs}
// ├── ./crates/jcode-base/src/recent_session_index/{backfill.rs, fingerprint.rs}
// ├── ./crates/jcode-base/src/session/{agent_models.rs, creation.rs, load_telemetry.rs, persistence.rs, prewarm.rs}
// ├── ./crates/jcode-base/src/session/{reload_handoff.rs, resume_cache.rs, window_closures.rs}
// ├── ./crates/jcode-base/src/session/persistence/{load.rs, save.rs}
// ├── ./crates/jcode-base/src/session/persistence/load/{replay.rs} ./crates/jcode-base/src/side_panel/{document.rs}
// ├── ./crates/jcode-base/src/sidecar/{client.rs, transport.rs} ./crates/jcode-base/src/skill/{import.rs, parse.rs}
// ├── ./crates/jcode-base/src/todo/{persistence.rs} ./crates/jcode-base/src/usage/{accessors.rs, account_probes.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_fable_reset.rs, anthropic_fetch.rs, antigravity.rs, banked.rs, cache.rs}
// ├── ./crates/jcode-base/src/usage/{disk_cache.rs, flight.rs, provider_fetch.rs, recovery.rs, remote_accounts.rs}
// ├── ./crates/jcode-base/src/usage/{saved_accounts.rs, startup_snapshot.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/{transfer.rs} ./crates/jcode-base/src/usage/openai_reset/{automatic.rs}
// ├── ./crates/jcode-companion/src/{jarvis_launch.rs, jarvis_target.rs, lid_override.rs, server.rs, voice.rs}
// ├── ./crates/jcode-companion/src/voice/{capture.rs} ./crates/jcode-provider-cursor-runtime/src/agent_transport/{endpoint.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{catalog.rs, catalog_cache.rs, command.rs, lib.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/wire/{inbound.rs, replies.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{catalog.rs, generate.rs, http.rs, interactions.rs, lib_provider_impl.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding.rs, browser_catalog_refresh.rs, model_options.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_catalog_prefetch.rs, openai_credentials.rs, openai_provider_impl.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_http.rs, openai_stream_runtime.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_runtime_model_errors.rs, openai_usage_recording.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_websocket_prewarm.rs, openai_ws_cancel_recovery.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_ws_connect.rs, provider_setup.rs, request_modes.rs, stream_status.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{tenant.rs, ws_idle_policy.rs, ws_input.rs, ws_keepalive.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/chatgpt_web/{network.rs, page.rs, turn.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_provider_impl/{completion.rs, provider.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_http/{events.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{continuation.rs, continuation_response.rs, fresh.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{handshake.rs, http_recovery.rs, replay.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{background_refresh.rs, chat_completion.rs, model_catalog.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{ollama_context.rs, openrouter_sse_stream.rs, profile_config.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{profile_refresh.rs, reasoning.rs, request_options.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs, runtime_flags.rs, runtime_identity.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/{attempt.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth.rs, auth_account_picker_saved_accounts.rs, auth_antigravity_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_login_exchange.rs, binary_watch.rs, cloud_environment.rs, commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_manual_subagent.rs, conversation_state.rs, handterm_native_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/{helpers_environment.rs, hotkey_feedback.rs, input.rs, jarvis_listen.rs}
// ├── ./crates/jcode-tui/src/tui/app/{jarvis_status.rs, local.rs, navigation_trace.rs, onboarding_flow_control.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_serverless_part_01.rs, onboarding_sim.rs, prompt_history_peer.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_storage.rs, prompt_history_writer.rs, remote_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_header_hint.rs, run_shell.rs, run_shell_remote_execution.rs, runtime_memory.rs}
// ├── ./crates/jcode-tui/src/tui/app/{shortcut_hints.rs, spinner_ticker.rs, swarm_hint.rs, tasks_dialog.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tasks_dialog_stop.rs, todos_remote_cache.rs, turn.rs, turn_memory.rs, ui_prefs.rs}
// ├── ./crates/jcode-tui/src/tui/app/{wake_stats.rs} ./crates/jcode-tui/src/tui/app/auth/{activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{compatible_activation.rs, completion.rs, google_oauth.rs, key_detection.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{login_input.rs, openai_oauth.rs, profile_input.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs} ./crates/jcode-tui/src/tui/app/commands/{help.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{navigation.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{execution.rs, failure.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{git_cache.rs, git_line_cache.rs, git_output.rs, git_watch.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{lifecycle.rs, wake.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, model_choice.rs, picker_cache.rs, remote_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, clipboard.rs, followups.rs, paste_dispatch.rs, paste_guard.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{reasoning_region.rs, session_save.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/input_images/{draft_types.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{history_control.rs, poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{wheel.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{projects.rs, startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{disconnected.rs, dispatch.rs, input_dispatch.rs, login_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{queue_recovery.rs, queued.rs, reconnect.rs, reconnect_helpers_01.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events.rs, tick.rs, watchdog.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{restore.rs, send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{session_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/queue_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, connect.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{catalog.rs, collaboration.rs, errors.rs, history.rs, injections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{progress.rs, session.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{runtime_reload.rs, session.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs} ./crates/jcode-tui/src/tui/app/remote_followups/{idle_send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_notifications/{content.rs} ./crates/jcode-tui/src/tui/app/replay_export/{todos.rs}
// ├── ./crates/jcode-tui/src/tui/app/run_shell/{execution.rs} ./crates/jcode-tui/src/tui/app/todo_completion/{report.rs}
// ├── ./crates/jcode-tui/src/tui/app/todos_view/{markdown.rs, payload.rs} ./crates/jcode-tui/src/tui/app/turn/{events.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn/{tool_events.rs} ./crates/jcode-tui/src/tui/app/window_account/{local.rs}
// ├── ./crates/jcode-tui/src/tui/{app_kv_cache_summary.rs, backend_cloud.rs, backend_protocol_io.rs, backend_screen.rs}
// ├── ./crates/jcode-tui/src/tui/{cloud_git.rs, cloud_git_stderr.rs, cloud_latency.rs, cloud_status.rs, connection.rs}
// ├── ./crates/jcode-tui/src/tui/{focus_carryover.rs, herdr.rs, justrust_status.rs, keybind.rs, markdown.rs, mermaid.rs}
// ├── ./crates/jcode-tui/src/tui/{screenshot.rs, terminal_modes.rs, terminal_setup.rs, theme_detect.rs, ui_frame_metrics.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_todo_changes.rs, window_visibility.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs, writer.rs} ./crates/jcode-tui/src/tui/dialog/{task_output.rs}
// ├── ./crates/jcode-tui/src/tui/terminal_events/{background.rs, report.rs}
// ├── ./crates/jcode-tui/src/tui/ui/draw_frame/{capture.rs} ./crates/jcode-tui/src/tui/ui_frame_metrics/{draw_calls.rs}
// ├── ./crates/jcode-tui/src/tui/ui_frame_metrics/{flicker.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_inventory/{loading.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{swarm_await.rs, swarm_notification.rs, todo_completion.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{usage_provider_card.rs, usage_report.rs}
// ├── ./crates/jcode-tui/src/tui/ui_prepare/{body_builder.rs} ./crates/jcode-voice/src/{command_capture.rs, continuous.rs}
// ├── ./crates/jcode-voice/src/{continuous_capture_loop.rs, dictation.rs, speech.rs}
// ├── ./crates/jcode-voice/src/dictation/{clients.rs, window.rs} ./crates/jcode-voice/src/global/{hotkey.rs}
// ├── ./src/bin/{tui_bench.rs} ./src/cli/acp/jcode_ext/{usage_windows.rs, worker_history.rs} ./src/cli/auth_test/{choice.rs}
// ├── ./src/cli/auth_test/{context_audit.rs, live_verification.rs, post_login.rs} ./src/cli/cloud_env/{private_transport.rs}
// ├── ./src/cli/cloud_managed/{connect.rs, proxy.rs} ./src/cli/cloud_move/{credentials.rs, departure.rs, repo_snapshot.rs}
// ├── ./src/cli/cloud_move/{return_session.rs, transport.rs} ./src/cli/cloud_move/transport/{bounded_output.rs}
// ├── ./src/cli/cloud_move/transport/{credentials.rs, preflight.rs} ./src/cli/{cloud_session_ops.rs, dispatch.rs, hot_exec.rs}
// ├── ./src/cli/{login.rs, startup.rs, terminal.rs, tui_launch.rs} ./src/cli/commands/menubar/{macos.rs}
// ├── ./src/cli/commands/provider_setup/{toml_edit.rs} ./src/cli/commands/{run_mcp_wait.rs, server_control.rs}
// ├── ./src/cli/commands/{todo_followup.rs} ./src/cli/commands/todo_followup/{gate_review.rs, todo_state.rs}
// ├── ./src/cli/dispatch/{default_launch.rs, server_commands.rs, server_lifecycle.rs, serverless_launch.rs}
// ├── ./src/cli/dispatch/server_lifecycle/{spawn.rs} ./src/cli/hot_exec/{install_update.rs, restart.rs, source_update.rs}
// ├── ./src/cli/login/{after_login.rs} ./src/cli/provider_init/{api_key_consent.rs, oauth_consent.rs}
// ├── ./src/cli/ssh_transport/{accept.rs} ./src/cli/startup/{update_check.rs} ./src/cli/terminal/{session_crash.rs}
// └── ./src/cli/terminal/{signals.rs} ./src/cli/tui_launch/{replay_command.rs}
//! Logging infrastructure for jcode
//!
//! Logs to ~/.jcode/logs/ with automatic rotation
//!
//! Supports thread-local context for server, session, provider, and model info.
//!
//! The implementation lives in the `jcode-logging` workspace crate so that this
//! very-high-fanout, low-churn subsystem forms a stable compile-cache boundary
//! and does not pull the root crate into rebuilds. This module is a thin facade
//! that preserves the existing `crate::logging::*` API for all call sites.

pub use jcode_logging::*;
