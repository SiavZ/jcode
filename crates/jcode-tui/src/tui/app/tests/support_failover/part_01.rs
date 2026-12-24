// Purpose: Create a mock local app, pin test homes, scope temporary configuration and expose test fixtures.
// Invariants: Keep the bounded runtime and shared test imports, avoid recursively locking rendering and flush caches after environment restoration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/provider_env.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/client_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/failover_prompt.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/repository_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: ratatui [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── ./crates/jcode-tui/src/tui/app/{agent_profiles.rs, auth_account_management.rs, auth_claude_cli_tests.rs, auth_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_cloud_tests.rs, commands_compact_tests.rs, commands_desktop.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_feedback_tests.rs, commands_tests.rs, compaction_notice_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{dialog_actions.rs, jarvis.rs, onboarding_serverless_part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_cache_tests.rs, prompt_history_failed_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_order_tests.rs, prompt_history_saved_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_storage_tests.rs, provider_recovery_status_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{queued_picker_submission_tests.rs, retained_contract_tests.rs, support.rs}
// ├── ./crates/jcode-tui/src/tui/app/{swarm_panel_key_tests.rs, terminal_title.rs, tests.rs, tests_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tests_input_scroll.rs, tests_turn_finalization.rs, tui_lifecycle_retry_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_startup.rs, tui_lifecycle_terminal_retry_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_context_cache_tests.rs, tui_state_sidebar_usage_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_widget_usage_tests.rs, usage_reset_tests.rs, usage_reset_widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{account_onboarding.rs, auto_recovery.rs, destinations.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{prepared_handoff.rs, progress.rs, queue.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_dispatch/{tests.rs} ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{dispatch.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tasks_dialog_stop/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{agent_profile_commands.rs, attachment_redirect.rs, auto_poke_cycles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{background_todo_dependencies.rs, cache_attribution.rs, cache_diagnostics.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_prompt_accounting.rs, cache_retention_routes.rs, cache_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, checkpoint_input.rs, clear_runtime_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{command_suggestions_cache.rs, credentials_changed_resend.rs, daemon_poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{final_response_followup.rs, held_retry_dispatch.rs, hotkey_feedback_e2e.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{identity.rs, idle_soft_interrupt_cancel.rs, image_placeholder_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_copy_selection.rs, input_image_provenance.rs, input_image_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_text_selection.rs, interleave_images_guard.rs, issue_1642_panel_dismiss.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_1685_bounded_auto_resume.rs, issue_496_input_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_497_copy_ctrl_c.rs, issue_544_paste_enter.rs, issue_605_clear_side_panel.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_699_ctrl_d_delete.rs, issue_998_model_status_overlay.rs, jump_to_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{keybinding_hot_reload.rs, kv_cache_provider_identity.rs, latex_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{live_api_cost.rs, local_account_route_pins.rs, long_transcript_scroll_perf.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{merge_command.rs, model_browser.rs, model_effort_step.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_picker_startup_tests.rs, native_citations.rs, oauth_login_link_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{oauth_login_progress.rs, onboarding_flow.rs, onboarding_flow_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_flow_telemetry.rs, onboarding_golden.rs, onboarding_sim.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{overnight_commands.rs, plugin_commands.rs, prompt_history_cross_session.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{prompt_history_lifecycle.rs, prompt_history_peer_owner.rs, provider_env.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{queued_commands.rs, reasoning_region.rs, recent_history.rs, release_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{reload_handoff.rs, reload_recovery_replay.rs, remote_events_reload_04.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_helpers_01.rs, remote_events_reload_05.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes.rs, remote_failover_routes_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_helpers_01.rs, remote_feedback_roles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, remote_model_picker_hotkeys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_reload_followup_tests.rs, remote_startup_input_04.rs, resize_anchor.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{resize_viewport.rs, resume_search_first.rs, resume_selection_intent.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{retained_cache_warning_tests.rs, rewind_boundaries.rs, rewind_checkpoint.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_recovery.rs, scroll_copy_03.rs, serverless_local_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{service_tier_dedup.rs, skill_invocation_multi_word.rs, skills_and_mcp.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{slash_command_boundaries.rs, smoothness_benchmark.rs, spinner_slash_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{ssh_remote.rs, state_model_poke_03.rs, state_model_poke_03_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{state_model_poke_03_turn_completion.rs, streaming_hash.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_no_inline_graph.rs, swarm_plan_reset_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{terminal_setup_command.rs, todo_card.rs, todo_card_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_completion.rs, todo_live_worker_lane_tests.rs, tool_duration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{usage_limit_resume.rs, voice_input.rs, window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/agent_profile_commands/{profile_picker.rs, profile_sources.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/attachment_redirect/{redirect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/{finished_cycles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_reports.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_01.rs, part_01_runtime_mode_status.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{release_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{command_dispatch.rs, command_help.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{panel_commands.rs, session_catchup.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{session_picker_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_overlay_regressions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_persistent_workflow.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_account_switch_tests.rs, remote_loop_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{usage_details.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_actions.rs, account_overview.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_routing.rs, improvement_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{usage_cards.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/{account_switch_retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/{clear_ack.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_copy_selection/{composer_autoscroll.rs, composer_drag.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_image_provenance/{image_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_text_selection/{remote_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/live_api_cost/{call_settlement.rs, receipt_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/model_browser/{model_provider_scope.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/model_effort_step/{effort_preferences.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_eval/{flow_fidelity.rs, recovery_timing.rs, scorecard.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_eval/{screen_quality.rs, signal_coverage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{import_recovery.rs, login_choices.rs, onboarding_liveness.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{startup_validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_anchors.rs, reasoning_integrity.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, credential_breaker.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{external_turns.rs, guardrail_reroute.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{login_and_usage.rs, remote_debug_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{remote_retry_policy.rs, split_requests.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_failover_routes/{fallback_offers.rs, fallback_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_failover_routes/{route_confirmation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{account_acknowledgements.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_identity_lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_live_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{catalog_activity.rs, detailed_catalog.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{pending_model_switch.rs, picker_catalog_updates.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{picker_route_priority.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{catalog_refresh.rs, composer_editing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{composer_shortcuts.rs, local_submission.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{picker_effort_routes.rs, provider_route_picker_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{speed_selection.rs, subscription_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_01.rs, part_02.rs, paste_ownership_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs, startup_update_progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/{assistant_checkpoints.rs, checkpoint_composer.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_recovery/{remote_reconciliation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{chat_repaint.rs, panel_shortcuts.rs, reconnect_takeover.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{status_notice.rs, typing_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{clear_view_keys.rs, draft_undo.rs, remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{math_selection.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/{drag_selection.rs, edge_autoscroll.rs, selection_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/{selection_text.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{image_clicks.rs, image_draw.rs, image_zoom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{markdown_clicks.rs, panel_close.rs, panel_diff_focus.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{grouped_dm_badge.rs, history_anchors.rs, scroll_momentum.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{transcript_overlays.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{composer_keys.rs, diagram_layout.rs, panel_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{side_pane_extent.rs, streaming_rate.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{panel_image_preview.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{side_panel_input_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs, command_navigation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{wheel_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/{model_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{catalog_cache.rs, catalog_failures.rs, login_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_preview.rs, model_routes_ui.rs, prompt_history_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{provider_labels.rs, session_commands_ui.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{todo_confidence.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{out_of_credit_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{client_diagnostics.rs, failover_prompt.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{test_environment.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_02/{credential_fallback.rs, failover_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_clear.rs, plan_events.rs, plan_margin.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_preview.rs, plan_registry.rs, plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{streaming_commit.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{background_rows.rs, pinned_layout.rs, todo_expansion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_hit_testing.rs, todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/voice_input/{voice_history.rs}
// └── ./crates/jcode-tui/src/tui/app/tests/window_accounts_local/{account_preview.rs, account_responses.rs}
use super::*;
use crate::bus::{
    BackgroundTaskCompleted, BackgroundTaskProgress, BackgroundTaskProgressEvent,
    BackgroundTaskProgressKind, BackgroundTaskProgressSource, BackgroundTaskStatus, BusEvent,
    ClientMaintenanceAction, InputShellCompleted, SessionUpdateStatus, UpdateStatus,
};
use crate::tui::TuiState;
use ratatui::backend::Backend;
use ratatui::layout::Rect;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc as StdArc, Mutex as StdMutex};
use std::time::{Duration, Instant};

fn cleanup_background_task_files(task_id: &str) {
    let task_dir = crate::todo::store::background_task_dir();
    let _ = std::fs::remove_file(task_dir.join(format!("{}.status.json", task_id)));
    let _ = std::fs::remove_file(task_dir.join(format!("{}.output", task_id)));
}

pub(super) fn cleanup_reload_context_file(session_id: &str) {
    if let Ok(path) = crate::tool::selfdev::ReloadContext::path_for_session(session_id) {
        let _ = std::fs::remove_file(path);
    }
}

// Mock provider for testing
struct MockProvider;

#[async_trait::async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("Mock provider")
    }

    fn name(&self) -> &str {
        "mock"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(MockProvider)
    }
}

pub(crate) fn create_test_app() -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    // `clear_test_render_state_for_tests` wipes process-global render state
    // (flicker history, layout snapshots, copy targets) and internally takes
    // the shared render-state lock unless this thread already holds it. Do
    // not take `render_state_test_lock()` explicitly here: the mutex is not
    // reentrant, so tests that hold the lock and then build an app (e.g. the
    // pinned-todo-band render test) would self-deadlock, which hung the CI
    // TUI test step at its 35-minute job timeout.
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    // Keep background-task semantics without allocating a host-sized worker
    // pool per fixture (hosted machines can expose dozens of CPU cores).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

fn test_side_panel_snapshot(page_id: &str, title: &str) -> crate::side_panel::SidePanelSnapshot {
    crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some(page_id.to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: page_id.to_string(),
            title: title.to_string(),
            file_path: format!("/tmp/{page_id}.md"),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: format!("# {title}"),
            updated_at_ms: 1,
        }],
    }
}

/// Give this test thread a fresh jcode home of its own unless the test already
/// pinned one or holds the env lock and so owns `JCODE_HOME`. Tests without
/// the env lock run while others swap `JCODE_HOME`: following the variable put
/// a session's rewind checkpoint in another test's temp home, deleted before
/// the bind read it, and a home shared by all fixtures leaked one test's saved
/// accounts into another's header. `App::new_for_test_harness` calls this.
/// libtest runs each test on its own thread, so the home lasts one test.
pub(crate) fn pin_test_thread_home() {
    thread_local! {
        static HOME: std::cell::RefCell<Option<(crate::storage::JcodeDirPin, tempfile::TempDir)>> =
            const { std::cell::RefCell::new(None) };
    }
    if crate::storage::jcode_dir_is_pinned() || crate::storage::test_env_locked_by_current_thread()
    {
        return;
    }
    let temp = tempfile::tempdir().expect("test thread home");
    // Stores refuse symlinked paths (macOS /var -> /private/var).
    let path = temp
        .path()
        .canonicalize()
        .expect("canonical test thread home");
    let pin = crate::storage::pin_jcode_dir_to(path);
    HOME.with(|home| *home.borrow_mut() = Some((pin, temp)));
}

/// Run `f` holding the env lock, in a fresh `JCODE_HOME`, and restore the
/// whole environment afterwards. Use it for any test that persists state under
/// the home, reads config-derived state twice, or drives a login/activation.
fn with_temp_jcode_home<T>(f: impl FnOnce() -> T) -> T {
    let _guard = crate::storage::lock_test_env();
    let _provider_env = ProviderEnvGuard::clear();
    let temp = tempfile::tempdir().expect("tempdir");
    let env_guard = EnvSnapshotGuard::capture();
    let home = temp.path().canonicalize().expect("canonical test home");
    crate::env::set_var("JCODE_HOME", &home);
    crate::env::set_var("JCODE_GLOBAL_HOME", &home);
    // Preserve inherited telemetry opt-out env. In this crate telemetry-core is
    // a dependency, so cfg(test) does not stub its HTTP delivery path; inherited
    // opt-out must keep blocking delivery for tests that exercise onboarding.
    crate::auth::claude::set_active_account_override(None);
    crate::auth::codex::set_active_account_override(None);
    crate::auth::AuthStatus::invalidate_cache();
    // The config cache is keyed by content, not by home, so a config written
    // under the previous home would otherwise be read inside this one.
    crate::config::invalidate_config_cache();
    clear_persisted_test_ui_state();

    let result = f();

    // Restore env before flushing caches so nothing is re-cached from it.
    drop(env_guard);
    crate::auth::claude::set_active_account_override(None);
    crate::auth::codex::set_active_account_override(None);
    crate::auth::AuthStatus::invalidate_cache();
    crate::tui::app::helpers::clear_ambient_info_cache_for_tests();
    // Drop any config loaded from the temp home so it cannot leak into the next
    // test, which is process-global state shared across this suite.
    crate::config::invalidate_config_cache();
    result
}

/// Run `f` in a hermetic `JCODE_HOME` with reasoning display pinned to
/// `current`.
///
/// The reasoning-region tests assert live-then-anchored ("current") behaviour, but
/// the *default* display mode became `Off` when `show_thinking` was defaulted off
/// for new users (166e4444f). A temp home alone therefore no longer produces the
/// mode these tests describe: it produces the new default. Pin the mode
/// explicitly so the tests exercise the behaviour they document instead of
/// silently following a config default they do not control.
fn with_reasoning_current_home<T>(f: impl FnOnce() -> T) -> T {
    with_temp_jcode_home(|| {
        crate::config::Config::set_reasoning_display(crate::config::ReasoningDisplayMode::Current)
            .expect("pin reasoning display to current for the test config");
        crate::config::invalidate_config_cache();
        f()
    })
}

#[path = "part_01/provider_fixtures.rs"]
mod provider_fixtures;
use provider_fixtures::{
    create_named_provider_test_app, create_openrouter_spec_capture_test_app,
    create_refresh_summary_test_app, wait_for_model_picker_load,
};
#[path = "part_01/client_diagnostics.rs"]
mod client_diagnostics;
#[path = "part_01/test_environment.rs"]
mod test_environment;
use test_environment::{
    EnvRestoreGuard, EnvSnapshotGuard, clear_persisted_test_ui_state,
    ensure_test_jcode_home_if_unset,
};
#[path = "part_01/repository_fixtures.rs"]
mod repository_fixtures;
use repository_fixtures::{create_jcode_repo_fixture, create_real_git_repo_fixture};
#[path = "part_01/failover_prompt.rs"]
mod failover_prompt;
