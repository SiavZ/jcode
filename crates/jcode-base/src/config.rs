// Purpose: Expose shared and local settings, reload entry points and file operations through the configuration module.
// Invariants: Keep existing configuration paths stable and gate fixture modules on test builds.
// Outbound module/file tree:
// crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/config/change_report.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/default_file.rs
// ├── crates/jcode-base/src/config/display_summary.rs
// ├── crates/jcode-base/src/config/documented_examples_tests.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/config/jarvis_config_tests.rs
// ├── crates/jcode-base/src/config/schema.rs
// ├── crates/jcode-base/src/config/tools.rs
// ├── crates/jcode-base/src/config/voice.rs
// ├── crates/jcode-base/src/config_color_tests.rs
// ├── crates/jcode-base/src/config_mcp_tests.rs
// ├── crates/jcode-base/src/config_tests.rs
// └── crates/jcode-config-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/config.rs
// ├── ./crates/jcode-app-core/src/{agent.rs, agent_tests.rs, agent_tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_credential_route_tests.rs, channel.rs, mobile_push.rs, notifications.rs}
// ├── ./crates/jcode-app-core/src/{perf.rs, serverless_client_helpers_01.rs, session_account_routes.rs, session_accounts.rs}
// ├── ./crates/jcode-app-core/src/{session_launch.rs, session_window.rs} ./crates/jcode-app-core/src/agent/{compaction.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs, construction.rs, history_state.rs, provider.rs}
// ├── ./crates/jcode-app-core/src/agent/{tool_handoff.rs, tool_unlock.rs, turn_announcements.rs, turn_streaming_mpsc_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{tool_access.rs, tool_definitions.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs, events.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, checkpoint_input.rs, compile_remote.rs, deferred_tools.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{desktop_selfdev.rs, mcp_exposure.rs, mcp_remote_cache.rs, memory_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{rewind.rs, session_restore.rs, stream_events.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/deferred_tools/{announcements.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/mcp_remote_cache/{refresh.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/native_agent_route/{serverless_relay.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{identity.rs} ./crates/jcode-app-core/src/ambient/{manager.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner.rs, runner_cycle.rs, runner_projection.rs, runner_tests.rs}
// ├── ./crates/jcode-app-core/src/catchup/{markdown.rs} ./crates/jcode-app-core/src/perf/{tests.rs}
// ├── ./crates/jcode-app-core/src/protocol_tests/{core_events.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_cli_tests.rs, account_startup_tests.rs, background_wake.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions.rs, client_comm_message.rs, client_lifecycle_runtime.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_startup.rs, client_lifecycle_subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lightweight_control.rs, comm_session.rs, debug_model_choice.rs}
// ├── ./crates/jcode-app-core/src/server/{feedback_role_tests.rs, headless.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery_tests.rs, idle_hibernation.rs, initialization.rs}
// ├── ./crates/jcode-app-core/src/server/{lightweight_member.rs, live_context_tests.rs, maintenance.rs, power_activity.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_busy_tests.rs, runtime_special_commands.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_accounts.rs, runtime_ssh_host.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_transfer_snapshot.rs, tests.rs, turn_failover.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_failover_instance_tests.rs, usage_limit_resume_tests.rs, util.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{history.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{model_updates.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{auth_change.rs, routes.rs, settings.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{dispatch.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{settings.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_host/{files.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{followups.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, turn_end.rs, worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{workflow.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{completion.rs, routing_catalog.rs, routing_manifest.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/conversation/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/conversation/{native_history_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{channel.rs} ./crates/jcode-app-core/src/tool/{codemode.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate_schema_tests.rs, config_edit_notice.rs, config_edit_notice_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{swarm_model_schema.rs, tests_part_02.rs, tests_part_05.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{effect_tests.rs} ./crates/jcode-app-core/src/tool/selfdev/{mod.rs}
// ├── ./crates/jcode-app-core/src/update/{checks.rs} ./crates/jcode-base/src/auth/account_pool/{routes.rs}
// ├── ./crates/jcode-base/src/auth/{account_selector_tests.rs, claude_cli_completion.rs, claude_cli_completion_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_code.rs, claude_credential_source.rs, claude_external_refresh.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_refresh_part_1_tests.rs, claude_external_refresh_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_selection_tests.rs, claude_grant_store_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_intermediate_grant_tests.rs, claude_publication_tests.rs, claude_refresh_cas.rs}
// ├── ./crates/jcode-base/src/auth/{claude_refresh_transaction_part_1_tests.rs, claude_refresh_transaction_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_replacement.rs, claude_replacement_tests.rs, claude_shared_grant_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_source_store_tests.rs, claude_standalone_usage_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_validation_refresh_tests.rs, codex.rs, copilot.rs, copilot_auth_tests.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_endpoints.rs, copilot_enterprise_tests.rs, copilot_login.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_login_link_tests.rs, credential_sources.rs, cursor.rs, cursor_tests.rs}
// ├── ./crates/jcode-base/src/auth/{external.rs, gemini.rs, gemini_tests.rs, lifecycle_activation.rs, status_probes.rs}
// ├── ./crates/jcode-base/src/auth/claude/{accounts.rs, external.rs}
// ├── ./crates/jcode-base/src/auth/claude_shared_grant_tests/{admission.rs}
// ├── ./crates/jcode-base/src/auth/claude_tests/{external.rs} ./crates/jcode-base/src/auth/codex/{accounts.rs}
// ├── ./crates/jcode-base/src/auth/copilot/{credentials.rs} ./crates/jcode-base/src/auth/copilot_auth_tests/{files.rs}
// ├── ./crates/jcode-base/src/auth/cursor/{direct.rs} ./crates/jcode-base/src/auth/external/{trust.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{mod.rs} ./crates/jcode-base/src/{cloud_environment.rs, compaction.rs}
// ├── ./crates/jcode-base/src/{compaction_budget_tests.rs, compaction_tests_additional_tests.rs, config_color_tests.rs}
// ├── ./crates/jcode-base/src/{config_latex_tests.rs, config_mcp_tests.rs, config_preference_tests.rs, config_tests.rs}
// ├── ./crates/jcode-base/src/{config_tests_additional_tests.rs, embedding_backend.rs, hooks.rs, jev.rs, lib.rs, memory.rs}
// ├── ./crates/jcode-base/src/{memory_jev.rs, memory_jev_tests.rs, terminal_launch.rs}
// ├── ./crates/jcode-base/src/compaction/{strategy.rs} ./crates/jcode-base/src/config/{cache.rs, config_file.rs}
// ├── ./crates/jcode-base/src/config/{config_preferences.rs, default_file.rs, display_summary.rs}
// ├── ./crates/jcode-base/src/config/{documented_examples_tests.rs, env_overrides.rs, jarvis_config_tests.rs, schema.rs}
// ├── ./crates/jcode-base/src/config/env_overrides/{agents.rs, services.rs} ./crates/jcode-base/src/config_tests/{display.rs}
// ├── ./crates/jcode-base/src/config_tests/{hooks_and_tools.rs, persistence.rs, reload.rs}
// ├── ./crates/jcode-base/src/external_auth/{import.rs} ./crates/jcode-base/src/gateway/{control.rs, control_tests.rs}
// ├── ./crates/jcode-base/src/hooks/{feedback.rs, swarm_identity_gate_tests.rs}
// ├── ./crates/jcode-base/src/hooks/plugin_hooks/{discovery.rs} ./crates/jcode-base/src/jev/{route_resolution.rs}
// ├── ./crates/jcode-base/src/model_pricing/{lookup.rs} ./crates/jcode-base/src/prompt/{sections.rs}
// ├── ./crates/jcode-base/src/provider/{accessors.rs, account_failover.rs, anthropic.rs, catalog_memo.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_remote_routes.rs, catalog_routes.rs, catalog_routes_claude_code.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_tests.rs, chatgpt_web_instance.rs, chatgpt_web_tests.rs}
// ├── ./crates/jcode-base/src/provider/{config_default.rs, external.rs, model_reasoning.rs, profile_switch.rs}
// ├── ./crates/jcode-base/src/provider/{provider_defaults.rs, runtime_switch.rs, selection.rs, state.rs, stream_start.rs}
// ├── ./crates/jcode-base/src/provider/{stream_timeout.rs} ./crates/jcode-base/src/provider/catalog_routes/{openrouter.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{profile_tests.rs}
// ├── ./crates/jcode-base/src/provider/chatgpt_web_instance/{chrome.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_updates.rs} ./crates/jcode-base/src/provider/multi_provider/{pool.rs}
// ├── ./crates/jcode-base/src/provider/selection/{session.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_failover.rs, agent_failover.rs, anthropic_scopes.rs, automatic_reset.rs}
// ├── ./crates/jcode-base/src/provider/tests/{billing_failover.rs, billing_siblings.rs, catalog_discovery.rs, claude_code.rs}
// ├── ./crates/jcode-base/src/provider/tests/{issue_534_profile_preservation.rs, model_metadata.rs, model_resolution.rs}
// ├── ./crates/jcode-base/src/provider/tests/{model_resolution_additional_tests.rs, named_defaults.rs, runtime_delegation.rs}
// ├── ./crates/jcode-base/src/provider/tests/{session_binding.rs, startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs}
// ├── ./crates/jcode-base/src/provider_catalog/{profile_credentials.rs, profile_env.rs, static_models.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{credentials.rs}
// ├── ./crates/jcode-base/src/session/render/{final_text_tests.rs, history.rs}
// ├── ./crates/jcode-base/src/session_tests/{reasoning_render_tests.rs} ./crates/jcode-base/src/sidecar/{client.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_fable_reset.rs, claude_code.rs, claude_refresh_source_tests.rs}
// ├── ./crates/jcode-base/src/usage/{credential_cache_tests.rs} ./crates/jcode-base/src/usage/anthropic_fable_reset/{tests.rs}
// ├── ./crates/jcode-base/tests/{menubar_config.rs} ./crates/jcode-companion/src/{server.rs, voice.rs}
// ├── ./crates/jcode-companion/src/voice/{capture.rs} ./crates/jcode-provider-copilot-runtime/src/{enterprise_tests.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{lib.rs} ./crates/jcode-provider-grok-build-runtime/src/{tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{native_web_search.rs, provider_setup.rs, tenant.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{http_idle.rs, overload_retry.rs, web_catalog_notification.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{issue_1056_tests.rs, lib.rs, model_capabilities.rs, named_chat_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{ollama_context_tests.rs, openai_compatible_runtime.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_catalog_merge_tests.rs, openrouter_input_modalities_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_pricing_deadlock_tests.rs, openrouter_sse_stream.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_tests_additional_tests.rs, reasoning.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{wire_cases_1_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/{tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{azure_wire.rs, context_limits.rs, effort_selection.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{image_input.rs, model_switching.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{named_capabilities.rs, profile_options.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{reasoning_wire.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{activation.rs, auth_copilot_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{diagnostics.rs, settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_provider_settings.rs, cache_misses.rs, commands_colors.rs, commands_review.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_tests.rs, debug.rs, debug_bench.rs, effort_followup_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{hotkey_feedback.rs, inline_interactive_model_options_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_picker.rs, inline_interactive_tests.rs, jarvis_listen.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_commands.rs, model_context_countdown.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_fallback_recovery.rs, navigation_diagram_fit.rs, onboarding_flow.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_serverless_part_01.rs, prelude.rs, queued_picker_submission_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, saved_account_route_tests.rs, session_fields.rs, shortcut_hints.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{display.rs, help.rs, session.rs, settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_review/{prompts.rs} ./crates/jcode-tui/src/tui/app/debug/{scroll_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_bench/{latency.rs, scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_fixtures.rs} ./crates/jcode-tui/src/tui/app/helpers/{effort_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{agent_models.rs, diagnostics.rs, effort.rs, effort_step.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, helpers.rs, route_load.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, reasoning_region.rs, shortcuts.rs, streaming.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs} ./crates/jcode-tui/src/tui/app/navigation/{diagram.rs, mouse.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{panels.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{model_commands.rs, review_commands.rs, session_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{update.rs, workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{notifications.rs, stream.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_notifications/{file_activity_tests.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs, swarm_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{attachment_redirect.rs, auto_poke_cycles.rs, input_copy_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_1642_panel_dismiss.rs, jump_to_bottom.rs, keybinding_hot_reload.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{latex_command.rs, long_transcript_scroll_perf.rs, model_browser.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_effort_step.rs, oauth_login_link_tests.rs, onboarding_flow.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_flow_helpers_01.rs, recent_history.rs, release_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{reload_handoff.rs, reload_recovery_replay.rs, resize_anchor.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{resize_viewport.rs, resume_selection_intent.rs, rewind_checkpoint.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_recovery.rs, skill_startup.rs, ssh_remote.rs, state_model_poke_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_graph_inline.rs, swarm_plan_reset_tests.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_completion.rs, todo_live_worker_lane_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_yield.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_01.rs, part_01_runtime_mode_status.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_persistent_workflow.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_account_switch_tests.rs, remote_loop_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/model_effort_step/{effort_preferences.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_integrity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{history_previews.rs, interrupted_followups.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs, remote_rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, overload_replay.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{recovery_directives.rs, restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_02.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{chat_repaint.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{clear_view_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{badge_partial_selection.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{edit_expansion.rs, panel_close.rs, panel_diff_focus.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{composer_keys.rs, diagram_layout.rs, panel_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{panel_image_preview.rs, part_01_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_02.rs, side_panel_input_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{wheel_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{catalog_cache.rs, catalog_failures.rs, cerebras_login.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_activation.rs, provider_labels.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{failover_prompt.rs, provider_fixtures.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_02/{credential_fallback.rs, picker_providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_clear.rs, plan_margin.rs, plan_registry.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_expansion.rs, todo_hit_testing.rs}
// ├── ./crates/jcode-tui/src/tui/app/todos_view/{panel.rs} ./crates/jcode-tui/src/tui/app/voice_input/{preview.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{controls.rs} ./crates/jcode-tui/src/tui/{info_widget_tips.rs, jarvis.rs, keybind.rs}
// ├── ./crates/jcode-tui/src/tui/{markdown.rs, panel_state.rs, redraw_schedule.rs, render_state.rs, theme_detect.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_animations.rs, ui_diagram_pane.rs, ui_messages_tool_rendering.rs, ui_prepare.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_todo_stages_tests.rs, ui_viewport.rs} ./crates/jcode-tui/src/tui/keybind/{toggles.rs}
// ├── ./crates/jcode-tui/src/tui/ui/{body_cache.rs, full_prep_cache.rs}
// ├── ./crates/jcode-tui/src/tui/ui/draw_frame/{info_dock.rs, pane_layout.rs}
// ├── ./crates/jcode-tui/src/tui/ui_diagram_pane/{sizing.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{account_router_inventory.rs}
// ├── ./crates/jcode-tui/src/tui/ui_memory_estimates/{diagnostic_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{assistant_message.rs, assistant_message_tests.rs, background_task.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{background_task_tests.rs, edit_tool_diff_tests.rs, inline_diff_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{message_kinds.rs, overnight.rs, scheduled_run_tests.rs, swarm_message.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{swarm_message_tests.rs, system_message.rs, system_message_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{system_row_tests.rs, todo_assessment_update_tests.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_card_tests.rs, todo_completion.rs, todo_completion_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_dependency_tests.rs, todo_items.rs, todo_outcome_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_tool_output_tests.rs, tool_batch_children.rs, tool_card_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{tool_failure_row_tests.rs, tool_render_tests.rs, tool_row_tests.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{usage_card_tests.rs, usage_provider_card.rs}
// ├── ./crates/jcode-tui/src/tui/ui_pinned/{render.rs} ./crates/jcode-tui/src/tui/ui_prepare/{aux_memo.rs, body_builder.rs}
// ├── ./crates/jcode-tui/src/tui/ui_prepare/{body_cached.rs, frame_compose.rs, history_preview.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{thinking.rs}
// ├── ./crates/jcode-tui/src/tui/ui_todo_stages_tests/{live_status.rs, phases.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tools/{display_settings.rs} ./crates/jcode-tui/src/tui/ui_viewport/{chrome.rs, images.rs}
// ├── ./crates/jcode-tui/src/tui/ui_viewport/{pinned_todo_areas.rs} ./crates/jcode-voice/src/{dictation.rs}
// ├── ./crates/jcode-voice/src/nari/{prompt.rs} ./src/bin/{tui_bench.rs} ./src/bin/tui_bench/{bench_state.rs, report.rs}
// ├── ./src/bin/tui_bench/{tui_state.rs} ./src/cli/auth_test/{choice.rs, live_verification.rs}
// ├── ./src/cli/cloud_move/{credentials.rs} ./src/cli/commands/menubar/{helper_process.rs} ./src/cli/commands/{pair.rs}
// ├── ./src/cli/commands/{provider_setup.rs, todo_followup.rs} ./src/cli/commands/provider_setup/{toml_edit.rs}
// ├── ./src/cli/{dispatch.rs, startup.rs} ./src/cli/dispatch/{default_launch.rs, serverless_launch.rs}
// ├── ./src/cli/dispatch/tests/{model_selection.rs} ./src/cli/hot_exec/{install_update.rs} ./src/cli/login/{after_login.rs}
// ├── ./src/cli/login/{claude_code_instance.rs} ./src/cli/login/tests/{claude_code_reuse.rs}
// ├── ./src/cli/provider_init/{auto_detection.rs} ./src/cli/provider_init/tests/{explicit_credentials.rs}
// └── ./src/cli/provider_init/tests/{external_auth_consent.rs, runtime_init.rs} ./src/cli/startup/{update_check.rs}
//! Configuration file support for jcode
//!
//! Config is loaded from `~/.jcode/config.toml` (or `$JCODE_HOME/config.toml`)
//! Environment variables override config file settings.

pub use jcode_config_types::{
    AgentsConfig, AmbientConfig, AuthConfig, AutoJudgeConfig, AutoReviewConfig,
    CLAUDE_CODE_BIN_ENV, CLAUDE_CODE_DEFAULT_INSTANCE_ID, ClaudeCodeConfig,
    ClaudeCodeInstanceConfig, CompactionConfig, CompactionMode, CrossProviderFailoverMode,
    CustomWebSearchConfig, CustomWebSearchMethod, DiagramDisplayMode, DiagramPanePosition,
    DiffDisplayMode, DisplayConfig, FeatureConfig, GatewayConfig, HookCommands, HooksConfig,
    InfoWidgetLayout, KeybindingsConfig, LatexRenderingMode, LaunchHotkeyEntry,
    LaunchHotkeysConfig, MarkdownSpacingMode, MenubarConfig, NamedProviderAuth,
    NamedProviderConfig, NamedProviderModelConfig, NamedProviderType, NativeScrollbarConfig,
    NotificationsConfig, PowerConfig, ProviderCompactionConfig, ProviderConfig,
    ReasoningDisplayMode, ResumeOpenElsewhere, ResumeTimeMode, SafetyConfig, SessionConfig,
    SessionPickerResumeAction, SwarmSpawnMode, TerminalConfig, UpdateChannel, WebSearchConfig,
    WebSearchEngine,
};

mod cache;
pub mod change_report;
mod config_file;
mod default_file;
mod display_summary;
mod env_overrides;
mod environment;
mod schema;
mod tools;
mod voice;

pub use cache::{
    config, config_reload_generation, invalidate_config_cache, on_config_reloaded,
    recheck_config_cache,
};
pub use schema::{CloudConfig, Config, SelfDevConfig, ServerConfig, WakeMode};
pub use tools::{AcpConfig, McpToolsMode, ToolConfig, ToolSelection};
pub use voice::{
    CompanionConfig, DictationConfig, JarvisConfig, JarvisListeningConfig, JarvisSpeechConfig,
};

#[cfg(test)]
mod documented_examples_tests;
#[cfg(test)]
mod jarvis_config_tests;

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "config_mcp_tests.rs"]
mod mcp_tests;

#[cfg(test)]
#[path = "config_color_tests.rs"]
mod color_tests;
