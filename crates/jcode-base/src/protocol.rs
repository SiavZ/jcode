// Purpose: Expose shared wire messages, transport codecs and notification types through the base protocol path.
// Invariants: Re-export the shared crate so all clients use its type identities and serialization contract.
// Outbound module/file tree:
// crates/jcode-base/src/protocol.rs
// └── crates/jcode-protocol/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/protocol.rs
// ├── ./crates/jcode-app-core/src/{agent.rs, agent_tests_additional_tests.rs, protocol_memory.rs, protocol_tests.rs}
// ├── ./crates/jcode-app-core/src/{replay.rs, screen_context.rs, server.rs, serverless_client_helpers_02.rs}
// ├── ./crates/jcode-app-core/src/{serverless_todos.rs, session_accounts.rs, stream_batching.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor.rs, cache_monitor_tests.rs, cache_request.rs, compaction.rs}
// ├── ./crates/jcode-app-core/src/agent/{conversation_reset.rs, planning.rs, prompting.rs, prompting_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{retry_rollback_usage_tests.rs, session_access.rs, stream_request_preparation.rs}
// ├── ./crates/jcode-app-core/src/agent/{streaming.rs, swarm_reminder_tests.rs, tool_handoff.rs}
// ├── ./crates/jcode-app-core/src/agent/{tool_handoff_contract_tests.rs, turn_history.rs, turn_network_recovery_mpsc.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_ownership.rs, turn_streaming_mpsc.rs, turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/cache_request/{tests.rs} ./crates/jcode-app-core/src/agent/compaction/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs} ./crates/jcode-app-core/src/agent/messages/{attempt_usage.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs} ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs, events.rs, receive.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{mcp_remote_cache.rs, native_agent_route.rs, network_disconnect_recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{prompt_state.rs, sdk_prompt_tests.rs, session_accounts.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{soft_interrupt_images.rs, stream_events.rs, system_prompt_reminder.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{tool_streaming.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{interleave.rs, usage.rs}
// ├── ./crates/jcode-app-core/src/protocol_tests/{comm_requests.rs, comm_responses.rs, core_events.rs, misc_events.rs}
// ├── ./crates/jcode-app-core/src/protocol_tests/{randomized.rs, task_requests.rs}
// ├── ./crates/jcode-app-core/src/replay/{tests.rs} ./crates/jcode-app-core/src/replay/tests/{swarm.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup.rs, account_startup_cli_tests.rs, account_startup_control.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_replay_tests.rs, account_startup_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, account_switch.rs, account_usage.rs, bus_monitor.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_events.rs, debug_model_choice.rs, debug_swarm_write.rs, debug_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless.rs, headless_durable_recovery_tests.rs, headless_live_turn_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery.rs, headless_recovery_tests.rs, history_paging.rs}
// ├── ./crates/jcode-app-core/src/server/{history_timing.rs, instance.rs, live_context_tests.rs, live_status.rs, live_turn.rs}
// ├── ./crates/jcode-app-core/src/server/{premium_mode_control.rs, provider_control.rs, provider_control_busy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_model_events.rs, provider_control_replacement.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_tests.rs, request_watchdog.rs, runtime.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_commands_helpers_01.rs, runtime_mcp.rs, runtime_ssh_host.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_loops.rs, runtime_upgrade.rs, runtime_upgrade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_accounts_tests.rs, session_connections.rs, state.rs, state_fanout_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{state_turn_delivery_tests.rs, turn_failover.rs, turn_failover_helpers_01.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_stop_log.rs, usage_limit_resume.rs, usage_limit_resume_restore_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{capture.rs}
// ├── ./crates/jcode-app-core/src/server/account_usage/{runtime_reply.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug/{clients.rs, connection.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_swarm_write/{messages.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{transcript_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/headless_live_turn_tests/{wake_delivery.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/live_status/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs, execution.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{deferred_operations.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, auth_selection.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs, route_selection.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/session_accounts_tests/{pinning.rs}
// ├── ./crates/jcode-app-core/src/server/state/{swarm.rs} ./crates/jcode-app-core/src/server/state_fanout_tests/{benchmark.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{turn.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/live_relay/{progress.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation.rs, conversation_part_01.rs, swarm.rs, swarm_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm/{status.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs, pin_updates.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate.rs, communicate_tests.rs, creation_policy_tests.rs, debug_socket.rs}
// ├── ./crates/jcode-app-core/src/tool/{mcp_inspect.rs, registry_mcp.rs, registry_mcp_ready_tests.rs, registry_mcp_session.rs}
// ├── ./crates/jcode-app-core/src/tool/{sdk.rs, sdk_tests.rs} ./crates/jcode-app-core/src/tool/communicate/{directory.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{input.rs, messaging.rs, output.rs, plans.rs, status.rs, transport.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{workers.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{actions.rs, assignment.rs, background_wait.rs, end_to_end.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{input_format.rs, messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/registry_mcp/{readiness.rs} ./crates/jcode-app-core/src/tool/selfdev/{launch.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{mod.rs} ./crates/jcode-app-core/src/tool/tests/{sdk.rs, sdk_prompt_tests.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_enterprise_tests.rs, lifecycle.rs, lifecycle_activation.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs, mod.rs} ./crates/jcode-base/src/{bus.rs, lib.rs}
// ├── ./crates/jcode-base/src/{memory.rs} ./crates/jcode-base/src/config/{display_summary.rs, env_overrides.rs, voice.rs}
// ├── ./crates/jcode-base/src/memory/{activity.rs} ./crates/jcode-base/src/session/{lifecycle.rs, messages.rs, model.rs}
// ├── ./crates/jcode-base/src/session/render/{tools.rs} ./crates/jcode-base/src/session_tests/{export_redaction.rs}
// ├── ./crates/jcode-companion/src/{screen.rs, voice.rs} ./crates/jcode-companion/src/voice/{capture.rs}
// ├── ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{rejection.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{wiring.rs} ./crates/jcode-tui/src/tui/app/{commands_compact_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{dialog_actions.rs, jarvis.rs, runtime_types.rs, session_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tests_turn_finalization.rs, todos_remote_cache.rs, todos_view_tests.rs, turn_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/{window_fields.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard_paste_tests.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_usage.rs, chatgpt_web_efforts.rs, daemon_poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{final_response_followup.rs, issue_1685_bounded_auto_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_changed_fixture.rs, native_citations.rs, prompt_history_peer_owner.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{queued_commands.rs, recent_history.rs, release_history.rs, reload_handoff.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{reload_recovery_replay.rs, remote_events_reload_04.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_helpers_01.rs, remote_events_reload_05.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes.rs, remote_failover_routes_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_helpers_01.rs, remote_feedback_roles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, remote_startup_input_04.rs, rewind_boundaries.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_checkpoint.rs, rewind_recovery.rs, service_tier_dedup.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{skills_and_mcp.rs, smoothness_benchmark.rs, ssh_remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_graph_inline.rs, swarm_plan_no_inline_graph.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_reset_tests.rs, todo_live_worker_lane_tests.rs, tool_duration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{usage_limit_resume.rs, voice_input.rs, window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_account_switch_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/{reload_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{connection_phases.rs, history_previews.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{interrupted_followups.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs, remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{remote_rewind.rs, token_usage_streaming.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{interrupt_delivery.rs, observe_tools.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{part_02.rs, tool_stream_rollback.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, history_panel_authority.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{invalid_tool_resumes.rs, overload_replay.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{part_02.rs, recovery_directives.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs, tier_reports.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{credential_breaker.rs, external_turns.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{guardrail_reroute.rs, remote_debug_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{remote_retry_policy.rs, split_requests.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_failover_routes/{fallback_offers.rs, route_confirmation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_identity_lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{catalog_activity.rs, detailed_catalog.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{pending_model_switch.rs, picker_catalog_updates.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/{assistant_checkpoints.rs, checkpoint_composer.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_recovery/{remote_reconciliation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{reasoning_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{out_of_credit_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_events.rs, plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/voice_input/{voice_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/window_accounts_local/{account_preview.rs, account_responses.rs}
// ├── ./crates/jcode-tui/src/tui/{backend.rs, backend_accounts.rs, backend_auth.rs, backend_cloud.rs, backend_planning.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_planning_tests.rs, backend_protocol_io.rs, backend_screen.rs, backend_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{cloud_latency.rs, cloud_latency_tests.rs, dialog.rs, dialog_ask.rs, dialog_ask_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{dialog_rewind.rs, dialog_rewind_tests.rs, dialog_tasks.rs, dialog_tasks_tests.rs, jarvis.rs}
// ├── ./crates/jcode-tui/src/tui/{panel_state.rs, ui_prepare.rs} ./crates/jcode-tui/src/tui/backend/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{conversation.rs, settings.rs, soft_interrupts.rs, startup_accounts.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_accounts_tests.rs, startup_connection.rs, writer.rs}
// ├── ./crates/jcode-tui/src/tui/backend/tests/{controls.rs, frames.rs} ./crates/jcode-tui/src/tui/dialog/{answers.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_tests/{quota_rows.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{swarm_message.rs} ./crates/jcode-tui/src/tui/ui_prepare/{body_builder.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_stages/{agents.rs, lane_status.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_stages_tests/{blockers.rs, lanes.rs, live_status.rs}
// ├── ./crates/jcode-voice/src/{dictation.rs, dictation_tests.rs} ./src/cli/acp/jcode_ext/{observer.rs, usage_windows.rs}
// ├── ./src/cli/acp/jcode_ext/{worker_history.rs} ./src/cli/acp/{jcode_ext_tests.rs, wake_relay_tests.rs}
// ├── ./src/cli/acp/wake_relay_tests/{peer_turns.rs} ./src/cli/{commands.rs, commands_json_output.rs}
// ├── ./src/cli/commands/{json_output_usage_tests.rs, live_session.rs, server_control.rs}
// └── ./src/cli/ssh_transport/tests/{bridge.rs} ./src/cli/tui_launch/{plain_client.rs}
pub use jcode_protocol::*;
