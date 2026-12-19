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
// ├── ./crates/jcode-app-core/src/agent_tests/deferred_tools/{announcements.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{guardrail_recovery.rs, interrupt_delivery.rs, mcp_exposure.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{memory_history.rs, prompt_state.rs, response_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{session_restore.rs, stream_events.rs, stream_routes.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/retention_readiness/{journey.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs} ./crates/jcode-app-core/src/{ambient.rs}
// ├── ./crates/jcode-app-core/src/ambient/{delivery.rs, delivery_tests.rs, persistence.rs, queue_transaction_tests.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_cycle.rs, runner_projection.rs, scheduler.rs}
// ├── ./crates/jcode-app-core/src/ambient/prompt/{observations.rs} ./crates/jcode-app-core/src/mobile_push/{delivery.rs}
// ├── ./crates/jcode-app-core/src/replay/{loading.rs} ./crates/jcode-app-core/src/server/account_startup/{pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_lifecycle_tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_metadata.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{session_metadata.rs, session_services.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{diagnostics.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs, transcript_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs, service_tier.rs}
// ├── ./crates/jcode-app-core/src/session_commands/{lookup.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/tool/agentgrep/{context.rs} ./crates/jcode-app-core/src/tool/ambient/{schedule_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{applet_tests.rs, codemode.rs, config_edit_notice_tests.rs, edit_stats.rs}
// ├── ./crates/jcode-app-core/src/tool/{file_diff.rs, lsp_special_file_tests.rs, lsp_tests.rs, panel_tests.rs, sdk_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{side_panel_tests.rs, skill_generation.rs, skill_tests.rs, tests_additional_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{tests_part_01.rs, tests_part_02.rs, tests_part_05.rs}
// ├── ./crates/jcode-app-core/src/tool/bash_tests/{background_timeouts.rs, foreground.rs, handoff.rs, progress_reporting.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{assign_next.rs, messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/memory/{tests.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{approval_tests.rs, effect_tests.rs, execution_guard.rs, grant_store.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{guard_tests.rs} ./crates/jcode-app-core/src/tool/selfdev/{build_lock.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_requests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/tests/{builds.rs, reconciliation.rs, session_actions.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{external.rs, opencode.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs, sdk.rs, sdk_prompt_tests.rs}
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
// ├── ./crates/jcode-base/src/auth/{refresh_state.rs, router_transfer.rs, status_cache.rs, test_sandbox.rs, tests.rs}
// ├── ./crates/jcode-base/src/auth/{validation.rs} ./crates/jcode-base/src/auth/antigravity/{tests.rs}
// ├── ./crates/jcode-base/src/auth/claude/{accounts.rs, external.rs}
// ├── ./crates/jcode-base/src/auth/claude_refresh_transaction_tests/{aliases.rs}
// ├── ./crates/jcode-base/src/auth/claude_shared_grant_tests/{admission.rs}
// ├── ./crates/jcode-base/src/auth/claude_tests/{external.rs} ./crates/jcode-base/src/auth/codex/{credentials.rs}
// ├── ./crates/jcode-base/src/auth/copilot/{token_files.rs} ./crates/jcode-base/src/auth/copilot_auth_tests/{files.rs}
// ├── ./crates/jcode-base/src/auth/external/{formats.rs, profile_tests.rs, sources.rs}
// ├── ./crates/jcode-base/src/auth/google/{login.rs, tests.rs} ./crates/jcode-base/src/auth/lifecycle_tests/{mod.rs}
// ├── ./crates/jcode-base/src/auth/muse/{store.rs} ./crates/jcode-base/src/auth/oauth/{claude_profile.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{basic.rs} ./crates/jcode-base/src/auth/refresh_state/{tests.rs}
// ├── ./crates/jcode-base/src/auth/tests/{commands_and_cache.rs, login_sources.rs, provider_status.rs}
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
// ├── ./crates/jcode-base/src/mobile_runner/{cloud.rs} ./crates/jcode-base/src/mobile_sync/{auto_enable.rs, state.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{wire_payload.rs} ./crates/jcode-base/src/mobile_sync_tests/{images.rs}
// ├── ./crates/jcode-base/src/mobile_sync_tests/{notifications.rs, structured.rs}
// ├── ./crates/jcode-base/src/model_pricing/{parsing_tests.rs, tests.rs} ./crates/jcode-base/src/model_usage/{tests.rs}
// ├── ./crates/jcode-base/src/opencode_db/{wal_tests.rs} ./crates/jcode-base/src/plugin/{activation.rs, data.rs}
// ├── ./crates/jcode-base/src/process_memory/{allocator.rs} ./crates/jcode-base/src/prompt/{guidance.rs, sections.rs}
// ├── ./crates/jcode-base/src/provider/{activation.rs, antigravity.rs, bedrock_placeholder_default_tests.rs, catalog_memo.rs}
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
// ├── ./crates/jcode-base/src/usage/{flight_tests.rs, local_activity.rs, remote_accounts.rs, startup_snapshot.rs, tests.rs}
// ├── ./crates/jcode-base/src/usage/cache/{account_snapshot_tests.rs} ./crates/jcode-base/src/usage/disk_cache/{locks.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/{tests.rs, transfer.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/tests/{deadlines.rs} ./crates/jcode-base/src/usage/openai_reset/{automatic.rs}
// ├── ./crates/jcode-base/src/usage/openai_reset/{tests.rs} ./crates/jcode-base/src/usage/startup_snapshot/{tests.rs}
// ├── ./crates/jcode-base/src/usage/tests/{accounts.rs} ./crates/jcode-companion/src/{lid_override.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{transport.rs} ./crates/jcode-provider-copilot-runtime/src/{catalog.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{copilot_tests.rs, enterprise_tests.rs, lifecycle.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{endpoint.rs, tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{cursor_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{catalog.rs, catalog_tests.rs, developer_api_tests.rs, gemini_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding_tests.rs, openai_tests.rs, openai_usage_recording.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_ws_cancel_recovery.rs, tenant_native_tests.rs, tenant_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{transport_scope_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/account_binding_tests/{catalog_binding.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{account_refresh.rs, cache_affinity.rs, cancelled_replay.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{catalog_tiers.rs, http_idle.rs, models_state.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{opaque_recovery.rs, overload_retry.rs, parsing_tools.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_cancellation.rs, persistent_prefix.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_terminal.rs, reasoning_payloads.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{response_endpoints.rs, socket_identity.rs, socket_state.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{terminal_recovery.rs, web_catalog_notification.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{web_catalog_review.rs, websocket_prewarm.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openai_compatible_runtime.rs, openrouter_tests.rs, profile_config.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot_tests.rs, azure.rs, login_input.rs, muse_stale_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_tests.rs, profile_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_command_unit_tests.rs, auth_account_commands_tests.rs, auth_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{cloud_environment.rs, helpers_tests.rs, hotkey_feedback.rs, inline_interactive.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, inline_interactive_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_flow.rs, onboarding_repair.rs, remote_effort_tests.rs, remote_header_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, shortcut_hints.rs, swarm_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{tests.rs} ./crates/jcode-tui/src/tui/app/cloud_environment/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{agents.rs} ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{request.rs} ./crates/jcode-tui/src/tui/app/helpers/{clipboard_helper.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{cloud_resume_tests.rs, remote_catalog.rs, resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{inline_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{startup.rs} ./crates/jcode-tui/src/tui/app/remote/{reconnect.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{reconnect_context_tests.rs, turn_identity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs} ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{auto_poke_cycles.rs, background_todo_dependencies.rs, cache_retention_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{jump_to_bottom.rs, keybinding_hot_reload.rs, latex_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{long_session_todo_mouse.rs, model_effort_step.rs, onboarding_sim.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{provider_env.rs, remote_events_reload_05.rs, remote_header_hint_facts.rs}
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
// ├── ./crates/jcode-tui/src/tui/ui_tests/{cloud_directories.rs, prepare.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{reasoning_history.rs, thinking.rs} ./crates/jcode-voice/src/{dictation.rs}
// ├── ./crates/jcode-voice/src/{dictation_tests.rs} ./crates/jcode-voice/src/dictation/{clients.rs}
// └── ./src/cli/commands/tests/{session_routing.rs}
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
