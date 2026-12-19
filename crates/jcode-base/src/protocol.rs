// Purpose: Expose shared wire messages, transport codecs and notification types through the base protocol path.
// Invariants: Re-export the shared crate so all clients use its type identities and serialization contract.
// Outbound module/file tree:
// crates/jcode-base/src/protocol.rs
// └── crates/jcode-protocol/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/protocol.rs
// ├── ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{events.rs, receive.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{prompt_state.rs, stream_events.rs}
// ├── ./crates/jcode-app-core/src/replay/tests/{swarm.rs} ./crates/jcode-app-core/src/server/debug/{clients.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{transcript_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs, route_selection.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs, pin_updates.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{directory.rs, input.rs, messaging.rs, output.rs, plans.rs, status.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{workers.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{actions.rs, messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/{creation_policy_tests.rs, debug_socket.rs, registry_mcp_session.rs, sdk.rs}
// ├── ./crates/jcode-app-core/src/tool/{sdk_tests.rs} ./crates/jcode-app-core/src/tool/tests/{sdk.rs, sdk_prompt_tests.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_enterprise_tests.rs, lifecycle.rs, lifecycle_activation.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs, mod.rs} ./crates/jcode-base/src/{bus.rs, lib.rs}
// ├── ./crates/jcode-base/src/{memory.rs} ./crates/jcode-base/src/config/{display_summary.rs, env_overrides.rs, voice.rs}
// ├── ./crates/jcode-base/src/memory/{activity.rs} ./crates/jcode-base/src/session/{lifecycle.rs, messages.rs, model.rs}
// ├── ./crates/jcode-base/src/session/render/{tools.rs} ./crates/jcode-base/src/session_tests/{export_redaction.rs}
// ├── ./crates/jcode-companion/src/{screen.rs, voice.rs} ./crates/jcode-companion/src/voice/{capture.rs}
// ├── ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs}
// ├── ./crates/jcode-provider-doctor/src/lifecycle_driver/tests/{rejection.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{wiring.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/{runtime_types.rs, session_fields.rs, turn_fields.rs, window_fields.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{history_previews.rs, interrupted_followups.rs, part_01.rs}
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
// ├── ./crates/jcode-tui/src/tui/{panel_state.rs} ./crates/jcode-tui/src/tui/backend/{controls.rs, conversation.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{settings.rs, soft_interrupts.rs, startup_accounts.rs, startup_accounts_tests.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs, writer.rs}
// ├── ./crates/jcode-tui/src/tui/backend/tests/{controls.rs, frames.rs} ./crates/jcode-tui/src/tui/dialog/{answers.rs}
// └── ./crates/jcode-voice/src/{dictation.rs, dictation_tests.rs}
pub use jcode_protocol::*;
