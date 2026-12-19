// Purpose: Expose shared logging, rotation and thread-local context to base consumers.
// Invariants: Use the same logging state across callers through the workspace logging crate.
// Outbound module/file tree:
// crates/jcode-base/src/logging.rs
// └── crates/jcode-logging/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/logging.rs
// ├── ./crates/jcode-app-core/src/agent/compaction/{image_recovery.rs} ./crates/jcode-app-core/src/agent/{construction.rs}
// ├── ./crates/jcode-app-core/src/agent/{history_state.rs, lifecycle.rs, status.rs, tool_history.rs}
// ├── ./crates/jcode-app-core/src/agent/interrupts/{delivery.rs} ./crates/jcode-app-core/src/agent/provider/{accounts.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{settings.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{continuation.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{session_options.rs, tool_definitions.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{events.rs, receive.rs, response.rs, tool_round.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{display.rs, receive.rs, response.rs, tool_round.rs}
// ├── ./crates/jcode-app-core/src/agents_status/{worker.rs} ./crates/jcode-app-core/src/ambient/{persistence.rs, runner.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_delivery.rs, scheduler.rs, workflow_mirror.rs}
// ├── ./crates/jcode-app-core/src/mobile_push/{delivery.rs, payload.rs} ./crates/jcode-app-core/src/overnight/{manifest.rs}
// ├── ./crates/jcode-app-core/src/overnight/{supervisor.rs} ./crates/jcode-app-core/src/server/{client_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_admission.rs, client_lifecycle_controls.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_disconnect.rs, client_lifecycle_events.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_provider.rs, client_lifecycle_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_startup.rs, client_lifecycle_subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_swarm_work.rs, client_lifecycle_turns.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{accounts.rs, auth_change.rs, routes.rs, settings.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{driver.rs, tickets.rs}
// ├── ./crates/jcode-app-core/src/{serverless_runtime.rs} ./crates/jcode-app-core/src/session_accounts/{pin_updates.rs}
// ├── ./crates/jcode-app-core/src/tool/{agentgrep.rs, batch.rs, client_approval.rs, codemode.rs, debug_socket.rs}
// ├── ./crates/jcode-app-core/src/tool/{edit_stats.rs, jcode_docs.rs, read.rs, registry_builtins.rs, registry_dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_output.rs, side_panel.rs, skill.rs, skill_generation.rs}
// ├── ./crates/jcode-app-core/src/tool/bg/{actions.rs} ./crates/jcode-app-core/src/tool/mcp/{connections.rs, dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{connection.rs, dispatch.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{build_reload.rs} ./crates/jcode-app-core/src/tool/session_search/{external.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{local.rs} ./crates/jcode-base/src/account_login/{local_identity.rs}
// ├── ./crates/jcode-base/src/{agent_def.rs, agent_profile_tools.rs, applets.rs, background.rs, browser.rs}
// ├── ./crates/jcode-base/src/{browser_chromium_diag.rs, browser_native_host.rs, browser_session.rs, browser_update.rs}
// ├── ./crates/jcode-base/src/{bus.rs, cache_invalidation.rs, client_focus.rs, embedding.rs, embedding_backend.rs}
// ├── ./crates/jcode-base/src/{embedding_stub.rs, file_history_link_count.rs, file_history_load.rs, hooks.rs, import.rs}
// ├── ./crates/jcode-base/src/{inherited_children.rs, lib.rs, memory.rs, memory_agent.rs, memory_jev.rs}
// ├── ./crates/jcode-base/src/{memory_judge_metrics.rs, memory_log.rs, memory_rerank.rs, mobile_runner.rs}
// ├── ./crates/jcode-base/src/{mobile_runner_local.rs, mobile_runner_process.rs, mobile_sync.rs, mobile_sync_helpers_01.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_thumbnail_cache.rs, model_pricing.rs, model_usage.rs, platform.rs}
// ├── ./crates/jcode-base/src/{power_inhibit.rs, process_memory.rs, project_trust.rs, provider_activity.rs}
// ├── ./crates/jcode-base/src/{provider_activity_oauth.rs, recent_session_index.rs, safety.rs, scratch_maintenance.rs}
// ├── ./crates/jcode-base/src/{session_telemetry.rs, skill.rs, storage.rs, subscription_notice.rs, telegram.rs}
// ├── ./crates/jcode-base/src/{terminal_launch.rs, todo.rs} ./crates/jcode-base/src/auth/{account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename.rs, claude_cli_completion.rs, claude_credential_source.rs, codex.rs}
// ├── ./crates/jcode-base/src/auth/{copilot_protocol.rs, credential_sources.rs, lifecycle_activation.rs, login_ui.rs}
// ├── ./crates/jcode-base/src/auth/{status_cache.rs, status_lookup.rs, validation.rs}
// ├── ./crates/jcode-base/src/auth/account_store/{display.rs, labels.rs} ./crates/jcode-base/src/auth/claude/{accounts.rs}
// ├── ./crates/jcode-base/src/auth/claude/{external.rs} ./crates/jcode-base/src/auth/oauth/{claude_tokens.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{openai_login_helpers.rs, openai_tokens.rs}
// ├── ./crates/jcode-base/src/auth/status_cache/{invalidation.rs} ./crates/jcode-base/src/auth/transfer/{files.rs}
// ├── ./crates/jcode-base/src/background/{adoption.rs, cancellation.rs, elapsed_review.rs, handoff.rs, reconciliation.rs}
// ├── ./crates/jcode-base/src/background/{registration.rs, reload.rs, status.rs}
// ├── ./crates/jcode-base/src/browser/{bridge_cli.rs, readiness.rs}
// ├── ./crates/jcode-base/src/cloud_environment/{private_files.rs} ./crates/jcode-base/src/compaction/{accounting.rs}
// ├── ./crates/jcode-base/src/compaction/{background.rs, recovery.rs, strategy.rs, summary_generation.rs}
// ├── ./crates/jcode-base/src/config/{cache.rs, config_file.rs, config_hotkeys.rs, config_migrations.rs}
// ├── ./crates/jcode-base/src/config/{config_preferences.rs, config_trust.rs}
// ├── ./crates/jcode-base/src/external_auth/{import.rs} ./crates/jcode-base/src/file_history/{transactions.rs}
// ├── ./crates/jcode-base/src/gateway/{authority.rs, config.rs, control.rs, http.rs, relay.rs}
// ├── ./crates/jcode-base/src/gmail/{messages.rs} ./crates/jcode-base/src/hooks/{dispatch.rs, feedback.rs, plugin_hooks.rs}
// ├── ./crates/jcode-base/src/hooks/plugin_hooks/{observers.rs} ./crates/jcode-base/src/import/{claude.rs, discovery.rs}
// ├── ./crates/jcode-base/src/import/{history.rs} ./crates/jcode-base/src/jev/{transport.rs}
// ├── ./crates/jcode-base/src/mcp/{client.rs, oauth.rs, plugin_source.rs, pool.rs, project_approval.rs, protocol.rs}
// ├── ./crates/jcode-base/src/mcp/{remote.rs, schema_cache.rs, trust.rs} ./crates/jcode-base/src/mcp/client/{stdio.rs}
// ├── ./crates/jcode-base/src/mcp/manager/{connect.rs, tools.rs} ./crates/jcode-base/src/mcp/oauth/{login.rs}
// ├── ./crates/jcode-base/src/mcp/pool/{sessions.rs} ./crates/jcode-base/src/mcp/protocol/{config.rs, load.rs, sources.rs}
// ├── ./crates/jcode-base/src/mcp/remote/{connection.rs, sse.rs} ./crates/jcode-base/src/memory/{activity.rs, extraction.rs}
// ├── ./crates/jcode-base/src/memory/{graph_store.rs, pending.rs, retrieval.rs, similarity.rs}
// ├── ./crates/jcode-base/src/message/{images.rs, redaction.rs} ./crates/jcode-base/src/mobile_runner/{cloud.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{auto_enable.rs, background.rs, host.rs, state.rs, thumbnail.rs, tools.rs}
// ├── ./crates/jcode-base/src/plugin/{activation.rs} ./crates/jcode-base/src/process_memory/{allocator.rs, retention.rs}
// ├── ./crates/jcode-base/src/provider/{accessors.rs, account_selection.rs, activation.rs, antigravity.rs, auth_change.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_memo.rs, catalog_refresh.rs, catalog_scheduler.rs, chatgpt_web.rs}
// ├── ./crates/jcode-base/src/provider/{chatgpt_web_instance.rs, completion.rs, credit_failover.rs, external.rs, fork.rs}
// ├── ./crates/jcode-base/src/provider/{model_provider_availability.rs, multi_provider.rs, openai.rs, openai_request.rs}
// ├── ./crates/jcode-base/src/provider/{openrouter.rs, session_restore.rs, stream_start.rs}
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
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{exec.rs} ./crates/jcode-provider-cursor-runtime/src/{lib.rs}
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
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{continuation.rs, continuation_response.rs, fresh.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{handshake.rs, http_recovery.rs, replay.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{background_refresh.rs, chat_completion.rs, model_catalog.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{ollama_context.rs, openrouter_sse_stream.rs, profile_config.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{profile_refresh.rs, reasoning.rs, request_options.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{runtime_construction.rs, runtime_flags.rs, runtime_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth.rs, auth_account_picker_saved_accounts.rs, auth_antigravity_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_login_exchange.rs, cloud_environment.rs, conversation_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{helpers_environment.rs, hotkey_feedback.rs, input.rs, local.rs, navigation_trace.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_flow_control.rs, onboarding_serverless_part_01.rs, onboarding_sim.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_peer.rs, prompt_history_storage.rs, prompt_history_writer.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_followups.rs, remote_header_hint.rs, run_shell.rs, run_shell_remote_execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/{runtime_memory.rs, shortcut_hints.rs, swarm_hint.rs, tasks_dialog.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tasks_dialog_stop.rs, turn.rs, turn_memory.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{activation.rs, compatible_activation.rs, completion.rs, google_oauth.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{key_detection.rs, login_input.rs, openai_oauth.rs, profile_input.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs} ./crates/jcode-tui/src/tui/app/commands/{help.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{navigation.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs} ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{git_cache.rs, git_line_cache.rs, git_output.rs, git_watch.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, model_choice.rs, picker_cache.rs, remote_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{session_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, clipboard.rs, followups.rs, paste_dispatch.rs, paste_guard.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{reasoning_region.rs, session_save.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/input_images/{draft_types.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{wheel.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{projects.rs, startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{disconnected.rs, dispatch.rs, input_dispatch.rs, login_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{queue_recovery.rs, queued.rs, reconnect.rs, reconnect_helpers_01.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events.rs, tick.rs, watchdog.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{session_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/queue_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, connect.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{catalog.rs, collaboration.rs, errors.rs, history.rs, injections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{progress.rs, session.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{session.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs} ./crates/jcode-tui/src/tui/app/remote_followups/{idle_send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_notifications/{content.rs} ./crates/jcode-tui/src/tui/app/replay_export/{todos.rs}
// ├── ./crates/jcode-tui/src/tui/app/run_shell/{execution.rs} ./crates/jcode-tui/src/tui/app/todos_view/{markdown.rs}
// ├── ./crates/jcode-tui/src/tui/app/todos_view/{payload.rs} ./crates/jcode-tui/src/tui/app/turn/{api_wait_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn/{events.rs, execute.rs, stream_input.rs, tool_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/window_account/{local.rs} ./crates/jcode-tui/src/tui/{app_kv_cache_summary.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_cloud.rs, backend_protocol_io.rs, backend_screen.rs, cloud_git.rs}
// ├── ./crates/jcode-tui/src/tui/{cloud_git_stderr.rs, cloud_latency.rs, cloud_status.rs, connection.rs, focus_carryover.rs}
// ├── ./crates/jcode-tui/src/tui/{herdr.rs, justrust_status.rs, keybind.rs, markdown.rs, mermaid.rs, screenshot.rs}
// ├── ./crates/jcode-tui/src/tui/{terminal_modes.rs, terminal_setup.rs, theme_detect.rs, window_visibility.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs, writer.rs} ./crates/jcode-tui/src/tui/dialog/{task_output.rs}
// ├── ./crates/jcode-tui/src/tui/terminal_events/{background.rs, report.rs} ./crates/jcode-voice/src/{command_capture.rs}
// ├── ./crates/jcode-voice/src/{continuous.rs, continuous_capture_loop.rs, dictation.rs, speech.rs}
// ├── ./crates/jcode-voice/src/dictation/{clients.rs, window.rs} ./crates/jcode-voice/src/global/{hotkey.rs}
// └── ./src/cli/dispatch/{server_lifecycle.rs} ./src/cli/dispatch/server_lifecycle/{spawn.rs}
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
