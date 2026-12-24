// Purpose: Assemble the TUI application state and declare its behavior modules.
// Invariants: Expand the state in app scope so all clients keep the same private fields and independent borrows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_antigravity_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/binary_watch.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/client_observation.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_colors.rs
// ├── crates/jcode-tui/src/tui/app/commands_desktop.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/commands_plan.rs
// ├── crates/jcode-tui/src/tui/app/commands_remote.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/copy_badge_state.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/experience.rs
// ├── crates/jcode-tui/src/tui/app/handterm_native_scroll.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app/idle_animation_repaint.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/inert_provider.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// ├── crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_repair.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/productivity.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote_header_hint.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/response_output.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/shared_names.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/slash_command_parser.rs
// ├── crates/jcode-tui/src/tui/app/spinner_ticker.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_history_marker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/support.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/terminal_liveness.rs
// ├── crates/jcode-tui/src/tui/app/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app/turn_timing.rs
// ├── crates/jcode-tui/src/tui/app/ui_prefs.rs
// ├── crates/jcode-tui/src/tui/app/update_rehearsal.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/wake_stats.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/app_cache_prefix.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// └── crates/jcode-tui/src/tui/app_kv_cache_summary.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app.rs
// ├── ./crates/jcode-tui/src/tui/app/{agent_profiles.rs, auth.rs, auth_account_add_replace.rs, auth_account_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_management.rs, auth_account_picker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_inline_claude.rs, auth_account_picker_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_workflow.rs, auth_antigravity_cli.rs, auth_claude_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli_control.rs, auth_claude_cli_tests.rs, auth_login_exchange.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_progress.rs, auth_provider_settings.rs, auth_subscription_status.rs, auth_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{cache_baseline.rs, cache_diagnostics.rs, cache_fingerprints.rs, cache_misses.rs}
// ├── ./crates/jcode-tui/src/tui/app/{cache_request.rs, cache_usage.rs, catchup.rs, commands.rs, commands_cloud_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_cloud_tests.rs, commands_colors.rs, commands_compact.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_compact_tests.rs, commands_desktop.rs, commands_feedback.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_feedback_tests.rs, commands_git_status.rs, commands_improve.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_manual_subagent.rs, commands_metadata_tests.rs, commands_overnight.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_plan.rs, commands_remote.rs, commands_review.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_review_clone_tests.rs, commands_tests.rs, compaction_notice_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_accounts.rs, completion_arguments_agents.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_connection.rs, completion_arguments_presentation.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_session.rs, completion_arguments_settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_candidates.rs, completion_models.rs, conversation_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{copy_selection.rs, debug_bench.rs, debug_bench_fixture.rs}
// ├── ./crates/jcode-tui/src/tui/app/{debug_bench_scroll_content.rs, debug_cmds.rs, debug_dm_fixture.rs}
// ├── ./crates/jcode-tui/src/tui/app/{debug_picker_state.rs, debug_script.rs, dialog_actions.rs, handterm_native_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/{hotkey_feedback.rs, image_shortcuts.rs, inline_interactive_model_options.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_picker.rs, inline_interactive_tests.rs, input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{input_dropped_files.rs, input_help.rs, input_helpers_01.rs, input_images.rs}
// ├── ./crates/jcode-tui/src/tui/app/{input_key_dispatch.rs, input_selection.rs, jarvis.rs, justrust_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context.rs, model_context_budget.rs, model_context_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_compaction_retry.rs, model_context_countdown.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_failover_notices.rs, model_context_fallback_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_helpers_01.rs, model_context_offers.rs, model_context_recovery_log.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_switching.rs, model_context_turn_error.rs, model_context_usage_cards.rs}
// ├── ./crates/jcode-tui/src/tui/app/{navigation.rs, navigation_diagram_fit.rs, navigation_repository_links.rs}
// ├── ./crates/jcode-tui/src/tui/app/{navigation_trace.rs, oauth_telemetry.rs, onboarding_flow_control.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_flow_control_helpers_01.rs, onboarding_serverless_part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_sim.rs, panel_controls.rs, productivity.rs, prompt_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_peer.rs, prompt_history_switch.rs, provider_recovery_status_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{redraw_schedule_debug.rs, replay.rs, replay_export.rs, replay_export_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay_live.rs, replay_snapshot_tests.rs, retained_contract_tests.rs, retry_policy.rs}
// ├── ./crates/jcode-tui/src/tui/app/{rewind.rs, run_shell.rs, run_shell_remote_execution.rs, run_shell_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{runtime_memory.rs, serverless_recovery.rs, session_usage.rs, shortcut_hints.rs}
// ├── ./crates/jcode-tui/src/tui/app/{split_view.rs, state_ui.rs, state_ui_cache_details.rs, state_ui_cache_stats.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_context_report.rs, state_ui_debug_socket.rs, state_ui_display_stats.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_info.rs, state_ui_info_helpers.rs, state_ui_input_helpers.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_input_helpers_onboarding.rs, state_ui_input_helpers_onboarding_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_input_undo.rs, state_ui_maintenance.rs, state_ui_maintenance_cards.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance_merge.rs, state_ui_messages.rs, state_ui_messages_clear.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_compacted_history.rs, state_ui_messages_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_overnight.rs, state_ui_messages_paging.rs, state_ui_messages_tasks.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_panels.rs, state_ui_panels_apply.rs, state_ui_reload_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_runtime.rs, state_ui_runtime_turn_stats.rs, state_ui_skills_report.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_startup_input.rs, state_ui_storage_recovery.rs, subscribe_nudge.rs, support.rs}
// ├── ./crates/jcode-tui/src/tui/app/{swarm_hint.rs, swarm_navigation.rs, swarm_panel_key_tests.rs, tasks_dialog.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tasks_dialog_stop.rs, terminal_setup_command.rs, tests_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle.rs, tui_lifecycle_helpers_01.rs, tui_lifecycle_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_initial_state.rs, tui_lifecycle_keybindings.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_reload_input.rs, tui_lifecycle_remote_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_retry_tests.rs, tui_lifecycle_runtime.rs, tui_lifecycle_runtime_dev.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_session.rs, tui_lifecycle_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_terminal_retry_tests.rs, tui_state.rs, tui_state_activity.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_context.rs, tui_state_context_cache_tests.rs, tui_state_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_inline_swarm.rs, tui_state_inline_swarm_tests.rs, tui_state_panel.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_presentation.rs, tui_state_remote_identity.rs, tui_state_session.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_snapshot_policy.rs, tui_state_widget.rs, tui_state_widget_usage.rs, turn.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_memory.rs, turn_notify.rs, turn_recovery_tests.rs, turn_system_reminder.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_usage_tests.rs, update_rehearsal.rs, usage_limit_notice.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_remote_recovery.rs, usage_reset.rs, usage_reset_quota.rs, usage_reset_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_reset_widget_tests.rs, window_account.rs}
// ├── ./crates/jcode-tui/src/tui/app/agent_profiles/{sources.rs} ./crates/jcode-tui/src/tui/app/auth/{activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot.rs, auth_copilot_tests.rs, auth_muse.rs, azure.rs, claude_oauth.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{compatible_activation.rs, completion.rs, external_import.rs, google_oauth.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{grok_build.rs, jcode_account.rs, key_detection.rs, key_prompts.rs, login_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{logout.rs, muse_stale_tests.rs, muse_tests.rs, openai_oauth.rs, profile_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{providers.rs} ./crates/jcode-tui/src/tui/app/auth_account_commands/{diagnostics.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, actions.rs, combined.rs, credentials.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{cycle.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/{management.rs, tables.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{login_keys.rs, onboarding.rs, picker.rs, poll.rs, private_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{start.rs, tests.rs} ./crates/jcode-tui/src/tui/app/commands/{agents.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{context.rs, display.rs, goals.rs, help.rs, metadata.rs, navigation.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{release.rs, session.rs, settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/poke/{todos.rs} ./crates/jcode-tui/src/tui/app/commands_cloud/{execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs, handoff.rs, request.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs, prompts.rs}
// ├── ./crates/jcode-tui/src/tui/app/commit_log/{controls.rs} ./crates/jcode-tui/src/tui/app/conversation_state/{features.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{notices.rs, recovery.rs, startup_notice.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/copy_selection/{keys.rs, mouse.rs} ./crates/jcode-tui/src/tui/app/debug/{presentation.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug/{scroll_state.rs} ./crates/jcode-tui/src/tui/app/debug_bench/{latency.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_bench/{scroll.rs, widgets.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs, cells.rs, debug_fixtures.rs, debug_render_stats.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs, migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_profile/{owned.rs} ./crates/jcode-tui/src/tui/app/debug_script/{assertions.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_heap_release/{tick.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{lifecycle.rs, tests.rs, wake.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{accounts.rs, agent_models.rs, agent_routes.rs, cache_signature.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{catalog_refresh.rs, cloud_resume_tests.rs, confirm.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{diagnostics.rs, effort_step.rs, entries.rs, favorites.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{filter_tests.rs, helpers.rs, keys.rs, model_choice.rs, openers.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{picker_cache.rs, preview.rs, preview_keys.rs, preview_request.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{provider_scopes.rs, remote_catalog.rs, resume.rs, route_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{session_actions.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, basic_keys.rs, clipboard.rs, clipboard_paste_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{control_keys.rs, drops.rs, editing.rs, events.rs, followups.rs, history.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{modal.rs, newline.rs, paste_completion.rs, paste_dispatch.rs, queue.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{reasoning_region.rs, redraw.rs, session_routing.rs, session_save.rs, shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{streaming.rs, submission.rs, word_boundaries.rs}
// ├── ./crates/jcode-tui/src/tui/app/input_images/{attachment.rs, draft.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{controls.rs, poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/{send.rs} ./crates/jcode-tui/src/tui/app/misc_ui/{overlays.rs}
// ├── ./crates/jcode-tui/src/tui/app/misc_ui/{throughput.rs} ./crates/jcode-tui/src/tui/app/navigation/{chat.rs, diagram.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{mouse.rs, panels.rs, targets.rs, wheel.rs}
// ├── ./crates/jcode-tui/src/tui/app/observe/{events.rs} ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{imports.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{navigation.rs, projects.rs, readiness.rs, startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/prompt_history/{search.rs} ./crates/jcode-tui/src/tui/app/replay/{events.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/replay_export/{todos.rs}
// ├── ./crates/jcode-tui/src/tui/app/replay_snapshot_tests/{dashboard_refresh.rs}
// ├── ./crates/jcode-tui/src/tui/app/rewind/{drafts.rs, local.rs} ./crates/jcode-tui/src/tui/app/run_shell/{execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/run_shell/{repaint.rs}
// ├── ./crates/jcode-tui/src/tui/app/serverless_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/session_usage/{open_call.rs} ./crates/jcode-tui/src/tui/app/split_view/{command.rs}
// ├── ./crates/jcode-tui/src/tui/app/split_view/{panel.rs} ./crates/jcode-tui/src/tui/app/swarm_navigation/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tasks_dialog_stop/{replies.rs} ./crates/jcode-tui/src/tui/app/terminal_title/{updates.rs}
// ├── ./crates/jcode-tui/src/tui/app/terminal_title/{work.rs} ./crates/jcode-tui/src/tui/app/tests/{agent_profile_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{attachment_redirect.rs, auto_poke_cycles.rs, background_todo_dependencies.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_diagnostics.rs, cache_prompt_accounting.rs, cache_retention_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, clear_runtime_state.rs, credentials_changed_resend.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{final_response_followup.rs, held_retry_dispatch.rs, idle_soft_interrupt_cancel.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{image_placeholder_commands.rs, input_copy_selection.rs, input_image_provenance.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_image_selection.rs, input_text_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_1685_bounded_auto_resume.rs, issue_496_input_routing.rs, jump_to_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{kv_cache_provider_identity.rs, live_api_cost.rs, local_account_route_pins.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{long_session_todo_mouse.rs, long_transcript_scroll_perf.rs, model_browser.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_effort_step.rs, model_picker_startup_tests.rs, oauth_login_progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_flow.rs, onboarding_flow_telemetry.rs, onboarding_golden.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_quality_first_fixture.rs, onboarding_recent_project_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_sim.rs, queued_commands.rs, recent_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_helpers_01.rs, remote_failover_routes_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_helpers_01.rs, remote_feedback_roles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, remote_reload_followup_tests.rs, resize_anchor.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{resize_viewport.rs, resume_selection_intent.rs, retained_cache_warning_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_boundaries.rs, serverless_local_resume.rs, skill_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{smoothness_benchmark.rs, spinner_slash_commands.rs, ssh_remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{streaming_hash.rs, swarm_plan_reset_tests.rs, todo_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{usage_limit_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/agent_profile_commands/{profile_sources.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/{finished_cycles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_yield.rs, provider_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{command_dispatch.rs, session_picker_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_overlay_regressions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_persistent_workflow.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_loop_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{improvement_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/live_api_cost/{call_settlement.rs, receipt_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/model_browser/{model_provider_scope.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/model_effort_step/{effort_preferences.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{onboarding_liveness.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_anchors.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{connection_phases.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{account_acknowledgements.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_identity_lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_live_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{status_notice.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{badge_partial_selection.rs, math_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{image_zoom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{grouped_dm_badge.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_navigation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{out_of_credit_tests.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/timed_loop/{commands.rs} ./crates/jcode-tui/src/tui/app/todo_completion/{report.rs}
// ├── ./crates/jcode-tui/src/tui/app/todos_view/{panel.rs} ./crates/jcode-tui/src/tui/app/turn/{events.rs, execute.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn/{response.rs, tool_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/update_sim/{playback.rs, progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/voice_input/{preview.rs} ./crates/jcode-tui/src/tui/app/window_account/{failover.rs}
// ├── ./crates/jcode-tui/src/tui/app/window_account/{local.rs, remote.rs} ./crates/jcode-tui/src/tui/{app_cache_prefix.rs}
// ├── ./crates/jcode-tui/src/tui/{app_helpers_01.rs, app_kv_cache_summary.rs, mod.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_interactive/{model_suggestions.rs} ./crates/jcode-tui/src/tui/ui_tests/{prepare.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/prepare/{frame_layout.rs, thinking.rs} ./src/cli/cloud_move/{handoff.rs}
#[path = "app_cache_prefix.rs"]
mod cache_prefix;

#[path = "app/cache_fingerprints.rs"]
mod cache_fingerprints;
mod cache_request;
use cache_fingerprints::*;
#[path = "app_kv_cache_summary.rs"]
mod kv_cache_summary;

mod prelude;
use prelude::*;
mod shared_names;
use shared_names::*;

pub(crate) use helpers::effort_display_label;
use helpers::*;

mod agent_profiles;
mod auth;
mod auth_account_picker_saved_accounts;
mod auth_antigravity_cli;
mod auth_remote;
mod cache_diagnostics;
mod catchup;
mod commands;
mod commit_log;
pub(crate) use commit_log::CommitLogOverlay;
mod cloud_environment;
mod commands_cloud;
mod commands_colors;
mod commands_desktop;
mod commands_dispatch;
mod commands_improve;
mod commands_overnight;
mod commands_plan;
mod commands_remote;
mod commands_review;
mod conversation_state;
mod copy_selection;
mod debug;
mod dialog_actions;
mod dictation;
mod event_wrappers;
mod handterm_native_scroll;
pub(crate) mod helpers;
mod hotkey_feedback;
pub(crate) mod idle_animation_repaint;
mod idle_heap_release;
mod idle_hibernation;
mod inline_interactive;
mod rewind;
mod tasks_dialog;
mod tasks_dialog_stop;
pub(crate) use inline_interactive::{model_picker_active_provider, split_model_picker_filter};
mod input;
mod input_help;
mod input_images;
mod input_selection;
mod jarvis;
mod jarvis_listen;
mod jarvis_status;
mod local;
mod misc_ui;
mod model_context;
mod navigation;
pub(crate) mod oauth_telemetry;
mod observe;
pub(crate) mod onboarding_flow;
mod onboarding_flow_control;
pub(crate) mod onboarding_graph;
mod onboarding_repair;
pub(crate) mod onboarding_serverless;
mod onboarding_sim;
mod prepared_recovery;
mod productivity;
mod prompt_history;
mod remote;
mod remote_header_hint;
mod remote_notifications;
mod replay;
mod serverless_recovery;
mod serverless_serving;
mod session_usage;
mod timed_loop;
pub use replay::ReplayFacts;
mod replay_export;
mod response_output;
#[cfg(test)]
mod retained_contract_tests;
pub(crate) mod run_shell;
mod runtime_memory;
mod shortcut_hints;
mod slash_command_parser;
mod spinner_ticker;
mod split_view;
mod state_ui;
mod state_ui_input_helpers;
mod update_rehearsal;
mod update_sim;
mod usage_limit_notice;
mod usage_remote_recovery;
mod usage_reset;
mod voice_input;
pub(crate) mod window_account;
pub(crate) use state_ui_input_helpers::{registered_command_entries, registered_command_names};
mod binary_watch;
mod justrust_status;
mod state_ui_history_marker;
mod state_ui_maintenance;
mod state_ui_messages;
mod state_ui_runtime;
mod state_ui_storage;
mod subscribe_nudge;
mod support;
mod swarm_hint;
mod swarm_navigation;
mod terminal_liveness;
mod terminal_setup_command;
mod terminal_title;
mod todo_completion;
mod todos_view;
mod wake_stats;
pub(crate) use todos_view::pinned_todos_payload_for_session;
pub(super) mod client_observation;
mod experience;
mod tui_lifecycle;
mod tui_lifecycle_runtime;
mod tui_state;
mod turn;
mod turn_memory;
mod turn_notify;
mod turn_timing;
mod ui_prefs;

pub(crate) use self::state_ui_storage::compact_display_messages_for_storage;

pub(crate) const COMMAND_SUGGESTION_VISIBLE_LIMIT: usize = 8;

#[path = "app/copy_badge_state.rs"]
mod copy_badge_state;

mod runtime_types;
pub use runtime_types::*;
mod inert_provider;
mod pending_actions;
use pending_actions::*;
mod accounting;
use accounting::*;

mod session_fields;
mod turn_fields;
mod window_fields;
// Keep one flat App so initializers and disjoint field borrows still work.
window_fields::define_app!();

mod cache_baseline;
#[path = "app_helpers_01.rs"]
mod cache_identity;
mod cache_misses;
mod cache_usage;
mod retry_policy;

#[cfg(test)]
pub(crate) mod tests;
