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
// ├── ./crates/jcode-app-core/src/agent/{tool_history.rs} ./crates/jcode-app-core/src/agent_tests/{memory_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{prompt_state.rs, session_restore.rs, stream_events.rs, tool_policy.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/retention_readiness/{journey.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{identity.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/channel/{tests.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{payload.rs} ./crates/jcode-app-core/src/mobile_push_tests/{payload_tests.rs}
// ├── ./crates/jcode-app-core/src/notifications/{desktop.rs} ./crates/jcode-app-core/src/server/debug_command_exec/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_model_choice/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{provider_hints.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime.rs} ./crates/jcode-app-core/src/serverless_runtime/byok/{completion.rs}
// ├── ./crates/jcode-app-core/src/session_launch/{runtime_context_tests.rs, windows.rs}
// ├── ./crates/jcode-app-core/src/tool/ambient/{schedule_tests.rs} ./crates/jcode-app-core/src/tool/{applet_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{apply_patch_tests.rs, config_edit_notice_tests.rs, edit_stats.rs, file_diff.rs}
// ├── ./crates/jcode-app-core/src/tool/{lsp.rs, lsp_special_file_tests.rs, lsp_tests.rs, panel_tests.rs, patch_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{side_panel_tests.rs, skill_tests.rs, tests_part_01.rs, tests_part_02.rs}
// ├── ./crates/jcode-app-core/src/tool/{tests_part_05.rs} ./crates/jcode-app-core/src/tool/bash/{execution.rs}
// ├── ./crates/jcode-app-core/src/tool/conversation_search/{tests.rs} ./crates/jcode-app-core/src/tool/lsp/{config.rs}
// ├── ./crates/jcode-app-core/src/tool/memory/{tests.rs} ./crates/jcode-app-core/src/tool/remote_exec/{connection.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_execution.rs, build_requests.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/reload/{finished_member_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision_stdio.rs}
// ├── ./crates/jcode-app-core/src/tool/todo_tests/{hierarchy.rs, plan_writes.rs}
// ├── ./crates/jcode-base/examples/{voice_intent_latency.rs} ./crates/jcode-base/src/account_login/{tests.rs}
// ├── ./crates/jcode-base/src/{agent_def_tests.rs, agent_profile.rs, applets.rs, browser.rs, browser_attestation_tests.rs}
// ├── ./crates/jcode-base/src/{browser_detect.rs, browser_native_host.rs, browser_safari.rs, browser_session.rs}
// ├── ./crates/jcode-base/src/{browser_session_tests.rs, browser_tests.rs, browser_update.rs, claude_live.rs, client_focus.rs}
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
// ├── ./crates/jcode-base/src/{skill_overrides.rs, skill_tests.rs, soft_interrupt_store_tests.rs, subscription_catalog.rs}
// ├── ./crates/jcode-base/src/{terminal_launch.rs, todo_native_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_pins_fixture_tests.rs, account_pool_rename.rs, account_pool_rename_tests.rs}
// ├── ./crates/jcode-base/src/auth/{active_method.rs, commands.rs, credential_sources.rs, env_facts.rs, external_tests.rs}
// ├── ./crates/jcode-base/src/auth/{lifecycle_activation.rs, oauth_refresh_cas_tests.rs, test_sandbox.rs, tests.rs}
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
// ├── ./crates/jcode-base/src/live_tests/{roster.rs, tests.rs} ./crates/jcode-base/src/memory/{extraction_tests.rs}
// ├── ./crates/jcode-base/src/memory/pending/{scoped_tests.rs} ./crates/jcode-base/src/memory_jev/{selection_tests.rs}
// ├── ./crates/jcode-base/src/message/{redaction.rs} ./crates/jcode-base/src/message/tests/{redaction.rs}
// ├── ./crates/jcode-base/src/mobile_runner/{cloud.rs} ./crates/jcode-base/src/mobile_sync/{host.rs}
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
// ├── ./crates/jcode-base/src/storage/{tests.rs} ./crates/jcode-base/src/todo/{lane_sync_tests.rs}
// ├── ./crates/jcode-base/src/todo/persistence/{tests.rs} ./crates/jcode-base/src/usage/{anthropic_response.rs}
// ├── ./crates/jcode-base/src/usage/{antigravity.rs, cache_snapshot_tests.rs, claude_refresh_source_tests.rs}
// ├── ./crates/jcode-base/src/usage/{compatible_reports.rs, credential_cache_tests.rs, flight_tests.rs, local_activity.rs}
// ├── ./crates/jcode-base/src/usage/{tests.rs} ./crates/jcode-base/src/usage/cache/{account_snapshot_tests.rs}
// ├── ./crates/jcode-base/src/usage/disk_cache/{tests.rs} ./crates/jcode-base/src/usage/tests/{accounts.rs}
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
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{account_refresh.rs, harness.rs}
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
// ├── ./crates/jcode-storage/src/{env_file_tests.rs, lib.rs, permissions.rs, runtime_dir.rs}
// ├── ./crates/jcode-telemetry-core/examples/{concurrency_probe.rs} ./crates/jcode-telemetry-core/src/concurrency/{tests.rs}
// ├── ./crates/jcode-telemetry-core/src/{consent.rs, state_support.rs} ./crates/jcode-telemetry-core/src/tests/{fixtures.rs}
// ├── ./crates/jcode-telemetry-core/tests/{session_creation_latency.rs} ./crates/jcode-terminal-image/src/{display.rs}
// ├── ./crates/jcode-terminal-image/src/display/{tests.rs} ./crates/jcode-terminal-launch/src/{candidates.rs, command.rs}
// ├── ./crates/jcode-terminal-launch/src/{lib.rs, lib_hook_commands.rs, lib_spawn_command.rs}
// ├── ./crates/jcode-terminal-launch/src/lib_tests/{part_01.rs, part_02.rs} ./crates/jcode-terminal-prompt/src/{qr.rs}
// ├── ./crates/jcode-tui-markdown/src/{adapter_parity_tests.rs, latex_dispatch.rs, markdown_latex_image.rs, markdown_links.rs}
// ├── ./crates/jcode-tui-markdown/src/{toolchain_tests.rs} ./crates/jcode-tui-markdown/tests/{latex_deferred_resolution.rs}
// ├── ./crates/jcode-tui-markdown/tests/{latex_draw_path_latency.rs} ./crates/jcode-tui-mermaid/src/{mermaid_cache_render.rs}
// ├── ./crates/jcode-tui-mermaid/src/{mermaid_runtime.rs, mermaid_viewport.rs, protocol.rs}
// ├── ./crates/jcode-tui-style/src/{color.rs} ./crates/jcode-tui-style/src/color/{tests.rs}
// ├── ./crates/jcode-tui-visual-debug/src/{lib.rs} ./crates/jcode-tui/src/tui/app/auth/{activation.rs, auth_copilot_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_stale_tests.rs, muse_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_antigravity_cli.rs, auth_claude_cli.rs, auth_tests.rs, cloud_environment.rs}
// ├── ./crates/jcode-tui/src/tui/app/{helpers.rs, helpers_environment.rs, helpers_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, inline_interactive_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{navigation_trace.rs, onboarding_flow.rs, onboarding_repair.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_storage_tests.rs, remote_tests.rs, replay.rs, replay_export.rs}
// ├── ./crates/jcode-tui/src/tui/app/{replay_export_tests.rs, retained_contract_tests.rs, run_shell.rs, shortcut_hints.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance.rs, state_ui_maintenance_merge.rs, swarm_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/{swarm_panel_key_tests.rs, tui_lifecycle_remote_startup.rs, tui_lifecycle_runtime.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_dev.rs, tui_state_panel.rs, tui_state_remote_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_sidebar_usage_tests.rs, turn_notify.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{command.rs, tests.rs} ./crates/jcode-tui/src/tui/app/commands/{agents.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{settings.rs} ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{request.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{destinations.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug/{presentation.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{clipboard.rs, clipboard_helper.rs, git_line_cache.rs, git_watch.rs, launch.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, picker_cache.rs, resume.rs, session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard.rs, inline_tests.rs, shell_commands.rs}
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
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{cache_equivalence_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{thinking.rs} ./crates/jcode-tui/src/{video_export.rs}
// ├── ./crates/jcode-voice/examples/{voice_recorder.rs, voice_startup_profile.rs}
// ├── ./crates/jcode-voice/src/{command_capture.rs, continuous_tests.rs, dictation.rs, dictation_tests.rs, speech.rs}
// ├── ./crates/jcode-voice/src/{tests.rs, timing.rs} ./crates/jcode-voice/src/continuous/{gate_eval.rs}
// ├── ./crates/jcode-voice/src/continuous/tests/{live.rs} ./crates/jcode-voice/src/dictation/{window.rs}
// ├── ./crates/jcode-voice/src/global/{hotkey.rs, session.rs} ./crates/jcode-voice/src/speech/{http.rs}
// ├── ./crates/jcode-voice/src/speech/http/{tests.rs} ./src/cli/cloud_move/{handoff.rs}
// ├── ./src/cli/commands/tests/{session_routing.rs} ./src/cli/dispatch/{server_lifecycle.rs}
// └── ./src/cli/dispatch/server_lifecycle/{spawn.rs}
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
