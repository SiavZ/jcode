// Purpose: Expose the provider contract and shared model, account, pricing and transport policies to adapters and clients.
// Invariants: Public module and root import paths remain stable. Production code denies unsafe operations.
// Outbound module/file tree:
// crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/account_routing.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/catalog_snapshot_tests.rs
// ├── crates/jcode-provider-core/src/chat_tool_calls.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-provider-core/src/completion_usage.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/lib_tests.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/model_names.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-provider-core/src/openai_schema.rs
// ├── crates/jcode-provider-core/src/pricing.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider_ports.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-core/src/request_compression.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/route_pricing.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/saved_account_route_tests.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-core/src/service_tier.rs
// ├── crates/jcode-provider-core/src/session_launch.rs
// ├── crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-core/src/usage_limit.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── crates/jcode-provider-core/src/ws_deflate.rs
// └── crates/jcode-usage-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/lib.rs
// ├── ./crates/jcode-app-core/examples/{serverless_parity_acceptance.rs} ./crates/jcode-app-core/src/agent/{cache_monitor.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor_tests.rs, model_usage_tests.rs, planning.rs, provider.rs}
// ├── ./crates/jcode-app-core/src/agent/{startup_accounts.rs, status.rs, streaming.rs, turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/messages/{attempt_usage.rs} ./crates/jcode-app-core/src/agent/provider/{accounts.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs, settings.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{tool_definitions.rs} ./crates/jcode-app-core/src/{agent_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_credential_route_tests.rs, mobile_push_summary.rs, network_retry.rs}
// ├── ./crates/jcode-app-core/src/{serverless_client_helpers_02.rs, serverless_client_tests.rs, serverless_runtime.rs}
// ├── ./crates/jcode-app-core/src/{session_account_routes.rs, session_env.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{api_routes.rs}
// ├── ./crates/jcode-app-core/src/ambient/{scheduler.rs} ./crates/jcode-app-core/src/server/{account_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_socket_tests.rs, account_startup_tests.rs, account_switch.rs}
// ├── ./crates/jcode-app-core/src/server/{client_completion.rs, client_lifecycle_part_05_tests.rs, client_state.rs}
// ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, headless_durable_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery_tests.rs, history_provider_label.rs, model_refresh.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control.rs, provider_control_model_events.rs, runtime_ssh_accounts.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_failover.rs, turn_failover_instance_tests.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-app-core/src/server/account_startup/{identity.rs, pin_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{discovery.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{diagnostics.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{routes.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_busy_tests/{failover.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_switch.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{policy.rs, tickets.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{credential_lifecycle.rs, exact_route.rs, gateway_provider.rs, handoff.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{inference.rs, live_relay.rs, routing_capability.rs, routing_catalog.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{routing_catalog_part_01.rs, routing_consent.rs, routing_manifest.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{worker_callback_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/tests/{receipts.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/handoff/{resume_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/inference/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{route_receipts.rs, worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{byok.rs, exact_route.rs, native_transport.rs, routing.rs, turn_usage.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/byok/{completion.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/live_routes_tests/{account_selection.rs}
// ├── ./crates/jcode-app-core/src/tool/{client_approval.rs, edit_tests.rs, tests_part_05.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate/{output.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{delivery_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs} ./crates/jcode-base/src/auth/{account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{account_selectors.rs, account_store.rs, active_method.rs, lifecycle.rs}
// ├── ./crates/jcode-base/src/auth/{oauth_source_refresh.rs, refresh_coordinator.rs, status_types.rs}
// ├── ./crates/jcode-base/src/auth/account_pool/{routes.rs} ./crates/jcode-base/src/auth/lifecycle/{frontier.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle/{preferences.rs, ranking.rs, selection.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{mod.rs, selection.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{claude_records.rs} ./crates/jcode-base/src/{browser_update.rs}
// ├── ./crates/jcode-base/src/{compaction_native_usage_tests.rs, compaction_tests.rs, model_usage.rs, session.rs}
// ├── ./crates/jcode-base/src/{session_telemetry.rs, sidecar.rs, sidecar_part_01_tests.rs}
// ├── ./crates/jcode-base/src/bus/{payloads.rs} ./crates/jcode-base/src/model_usage/{serving_route_tests.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/{accessors.rs, account_failover.rs, account_selection.rs, activation.rs, anthropic.rs}
// ├── ./crates/jcode-base/src/provider/{auth_change.rs, bedrock_placeholder_default_tests.rs, cache_retention.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_memo.rs, catalog_refresh.rs, catalog_remote_routes.rs, catalog_routes.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_claude_code.rs, catalog_routes_tests.rs, chatgpt_web.rs}
// ├── ./crates/jcode-base/src/provider/{chatgpt_web_tests.rs, compaction.rs, completion.rs, config_default.rs}
// ├── ./crates/jcode-base/src/provider/{conversation_lifecycle.rs, copilot.rs, credit_failover.rs, direct_profile_routes.rs}
// ├── ./crates/jcode-base/src/provider/{dispatch.rs, exports.rs, external.rs, failover.rs, fork.rs, jcode.rs, mod.rs}
// ├── ./crates/jcode-base/src/provider/{model_picker_routes.rs, model_provider_availability.rs, model_reasoning.rs, models.rs}
// ├── ./crates/jcode-base/src/provider/{models_catalog.rs, models_helpers_01.rs, multi_provider.rs, openai.rs, pricing.rs}
// ├── ./crates/jcode-base/src/provider/{profile_switch.rs, provider_defaults.rs, provider_impl.rs, registry.rs, request.rs}
// ├── ./crates/jcode-base/src/provider/{route_builders.rs, route_switch.rs, runtime_catalog.rs, runtime_features.rs}
// ├── ./crates/jcode-base/src/provider/{runtime_identity.rs, runtime_options.rs, runtime_switch.rs, selection.rs}
// ├── ./crates/jcode-base/src/provider/{session_restore.rs, startup.rs, startup_account_pins.rs, state.rs, stream_peek.rs}
// ├── ./crates/jcode-base/src/provider/{stream_start.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/account_failover/{exhaustion.rs, session.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{full.rs, native.rs, openrouter.rs, picker.rs, profile_tests.rs}
// ├── ./crates/jcode-base/src/provider/chatgpt_web/{catalog.rs} ./crates/jcode-base/src/provider/models/{availability.rs}
// ├── ./crates/jcode-base/src/provider/models/{catalog_scope_tests.rs, catalog_updates.rs, model_catalog_state.rs}
// ├── ./crates/jcode-base/src/provider/multi_provider/{pool.rs, retry.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{auth_memo.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/selection/{session.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, refresh.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_exhaustion.rs, account_failover.rs, account_failover_api_pin.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_pins.rs, account_rotation.rs, account_routing_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{agent_failover.rs, agent_pool_priority.rs, auth_refresh.rs, automatic_reset.rs}
// ├── ./crates/jcode-base/src/provider/tests/{billing_failover.rs, billing_siblings.rs, catalog_discovery.rs, catalog_memo.rs}
// ├── ./crates/jcode-base/src/provider/tests/{catalog_subscription.rs, claude_code.rs, compatible_identity.rs}
// ├── ./crates/jcode-base/src/provider/tests/{context_budget.rs, credential_defaults.rs, external_auth_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{failover_cases_1_tests.rs, fallback_failover.rs, fork_identity.rs}
// ├── ./crates/jcode-base/src/provider/tests/{issue_534_profile_preservation.rs, model_resolution.rs, named_defaults.rs}
// ├── ./crates/jcode-base/src/provider/tests/{openai_credentials.rs, pool_billing.rs, pool_targets.rs, profile_catalog.rs}
// ├── ./crates/jcode-base/src/provider/tests/{quota_recheck.rs, quota_snapshot.rs, resolution_cases_1_tests.rs}
// ├── ./crates/jcode-base/src/provider/tests/{route_transitions.rs, runtime_delegation.rs, saved_account_selection.rs}
// ├── ./crates/jcode-base/src/provider/tests/{session_binding.rs, startup_pool.rs, subscription_policy.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/session/{journal.rs}
// ├── ./crates/jcode-base/src/session/{message_helpers.rs, record.rs, remote_startup_snapshot.rs}
// ├── ./crates/jcode-base/src/sidecar/{response_helpers.rs, transport.rs}
// ├── ./crates/jcode-base/src/subscription_catalog/{tests.rs} ./crates/jcode-base/src/usage/{antigravity.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{account_failover_tests.rs, anthropic_tests_additional_tests.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{canonical_input_tests.rs, context_window.rs, credentials.rs, effort.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{error_classification.rs, instance.rs, lib.rs, lib_stream_retries.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{message_cases_1_tests.rs, messages.rs, oauth_credentials.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{oauth_credentials_tests.rs, provider.rs, reasoning_request.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{request_repair.rs, sse_event_processing.rs, tenant_native_tests.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{transport.rs, usage_limit_reset_tests.rs, usage_recording.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/account_failover_tests/{wire.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/anthropic_tests/{accounts.rs, endpoint.rs, quota.rs, reasoning_tests.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/anthropic_tests/{stream.rs, thinking.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/tests/{tenant_wire.rs} ./crates/jcode-provider-bedrock/src/{lib.rs, models.rs}
// ├── ./crates/jcode-provider-bedrock/src/{provider.rs, tests.rs} ./crates/jcode-provider-bedrock/src/tests/{inference.rs}
// ├── ./crates/jcode-provider-bedrock/src/tests/{routes.rs} ./crates/jcode-provider-claude-code-runtime/src/{control.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{control_tests.rs, lib.rs, lifecycle.rs, process.rs, provider.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{session_turn.rs, settings.rs, tasks.rs, turn.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/process/{launch.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/translate/{limits.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/turn/{protocol.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{account_refresh.rs, agent_hook.rs, catalog.rs, file_routing.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{follow_up.rs, harness.rs, native_cases_1_tests.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{native_cases_2_tests.rs, profile_sources.rs, rewind.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{usage_lifecycle.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/history_continuity/{mod.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{catalog.rs, copilot_tests.rs, enterprise_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{lib_provider_impl.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/copilot_tests/{effort.rs, routing_tests.rs}
// ├── ./crates/jcode-provider-copilot/src/{lib.rs} ./crates/jcode-provider-core/src/{catalog_snapshot_tests.rs, lib_tests.rs}
// ├── ./crates/jcode-provider-core/src/{route_tests.rs, saved_account_route_tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{agent_transport.rs, command.rs, cursor_tests.rs, lib.rs, multiplexer.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{turn_tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests/{lifetime.rs}
// ├── ./crates/jcode-provider-grok-build-runtime/src/{lib.rs, tests.rs}
// ├── ./crates/jcode-provider-grok-build-runtime/src/tests/{chat_proxy.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding.rs, account_binding_tests.rs, lib.rs, model_selection.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{native_compaction.rs, openai_catalog_prefetch.rs, openai_credentials.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_credentials_tests.rs, openai_prewarm_request.rs, openai_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{provider_setup.rs, response_request.rs, tenant.rs, tenant_native_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{tenant_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/account_binding_tests/{catalog_binding.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/chatgpt_web/{turn.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_provider_impl/{completion.rs, provider.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{cache_affinity.rs, persistent_budget_payloads.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{reasoning_payloads.rs, web_catalog_notification.rs}
// ├── ./crates/jcode-provider-openai-runtime/tests/{chatgpt_web_live.rs, tenant_wire.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{azure_responses.rs, chat_completion.rs, issue_1056_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{muse_native_tests.rs, named_chat_tests.rs, ollama_context_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_catalog_merge_tests.rs, openrouter_input_modalities_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_provider_impl.rs, openrouter_stream_options_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_tests_additional_tests.rs, openrouter_wire_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{wire_cases_1_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{azure_wire.rs, catalog_refresh.rs, context_limits.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{effort_requests.rs, effort_selection.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{image_input.rs, model_switching.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{named_capabilities.rs, profile_options.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{reasoning_history.rs, reasoning_wire.rs}
// ├── ./crates/jcode-serverless/src/auth_proxy/{persistence.rs, routing.rs, vault.rs}
// ├── ./crates/jcode-serverless/src/{gateway.rs} ./crates/jcode-serverless/src/gateway/{turns.rs}
// ├── ./crates/jcode-serverless/src/gateway/turns/{client_error_body_tests.rs, errors.rs, reply.rs}
// ├── ./crates/jcode-serverless/src/gateway/turns_tests/{streaming.rs} ./crates/jcode-telemetry-core/src/{http.rs, usage.rs}
// ├── ./crates/jcode-telemetry-core/src/tests/{reports.rs} ./crates/jcode-tui/src/tui/app/{auth.rs, auth_account_picker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli.rs, auth_types.rs, commands_compact_tests.rs, debug_cmds.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive.rs, inline_interactive_catalog_validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options.rs, inline_interactive_model_options_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{oauth_telemetry.rs, remote_header_hint.rs, session_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{parser.rs, settings.rs, targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{credentials.rs, cycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{poke.rs} ./crates/jcode-tui/src/tui/app/inline_interactive/{catalog_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{entries.rs, helpers.rs, remote_catalog.rs, route_matching.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{route_tests.rs} ./crates/jcode-tui/src/tui/app/local/{usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{catalog.rs, errors.rs, history.rs, model_changed.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_retention_routes.rs, local_account_route_pins.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_helpers_01.rs, remote_failover_routes_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_identity_lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_01.rs} ./crates/jcode-tui/src/tui/{app_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_tests.rs, dialog.rs, dialog_tasks.rs, dialog_tasks_tests.rs, panel_state.rs}
// ├── ./crates/jcode-tui/src/tui/{render_state.rs} ./crates/jcode-tui/src/tui/ui_header/{account_router_inventory.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{header_tests.rs, persistent.rs, provider_label.rs, secondary.rs}
// └── ./src/cli/acp/{jcode_ext_tests.rs} ./src/cli/commands/tests/{session_routing.rs}
#![cfg_attr(not(test), deny(unsafe_code))]
mod model_catalog;
pub use model_catalog::{ModelCatalogSnapshot, ModelRoute};

pub mod account_pin;
pub mod account_routing;
pub mod anthropic;
pub mod attempt_tracker;
pub mod auth_mode;
pub mod catalog_metadata;
pub mod catalog_refresh;
pub mod chat_tool_calls;
pub mod cli_usage;
mod credentials;
pub use credentials::{CredentialMode, PremiumMode, ResolvedCredential};
pub mod failover;
pub mod fallback_pick;
pub mod fingerprint;
pub mod model_id;
pub mod model_names;
pub mod models;
mod native_tool;
pub mod openai_schema;
pub mod pricing;
pub mod provider_ports;
pub mod reasoning;
pub mod recovery;
pub mod request_compression;
pub mod retry_after;
pub mod selection;
pub mod service_tier;
pub use native_tool::{
    CLAUDE_MCP_REQUEST_PREFIX, NativeToolResult, NativeToolResultPayload, NativeToolResultSender,
    native_tool_call_id,
};
mod session_launch;
pub use session_launch::{
    InputAdmission, LaterApprover, SessionLaunchContext, ToolApprovalBinding, ToolApprover,
};
mod completion_usage;
pub use completion_usage::{
    SimpleCompletionUsage, display_response_model, nonempty_response_model,
};
mod simple_completion;
pub use simple_completion::{
    NativeCompactionResult, SimpleCompletionError, is_guardrail_stop_reason,
};
mod provider;
pub use provider::{EventStream, Provider, collect_simple_completion};
pub mod transport;
pub mod usage_limit;
pub mod ws_deflate;

pub use account_routing::{
    VAULT_ROUTING_MANIFEST_VERSION, VaultAccountRoute, VaultRoutingManifest, account_routing_rank,
    oauth_account_label, order_account_candidates, rotate_account_candidates,
};

pub use jcode_message_types::ServingAuth;
pub use jcode_message_types::cache::input_includes_cache;
pub use jcode_usage_types::{ModelUsage, compare_model_usage};
pub use transport::is_transient_transport_error;
pub use usage_limit::{
    AccountUsageLimit, account_usage_limit_marker, classify_account_usage_limit,
};

pub use account_pin::{AccountPin, AccountPinSlot, AccountProviderKind, AccountScope};
pub use anthropic::{
    ANTHROPIC_OAUTH_BETA_HEADERS, ANTHROPIC_OAUTH_BETA_HEADERS_1M, AnthropicContextMode,
    AnthropicReasoningCaps, anthropic_context_mode, anthropic_effectively_1m,
    anthropic_is_1m_model, anthropic_map_tool_name_for_oauth, anthropic_map_tool_name_from_oauth,
    anthropic_oauth_beta_headers, anthropic_reasoning_caps, anthropic_strip_1m_suffix,
};
pub use auth_mode::{
    AuthMode, AuthRoute, DualAuthProvider, pinned_mode_for, runtime_env_auth_route,
    runtime_env_pinned_mode,
};
pub use catalog_metadata::{
    ModelMetadata, copilot_model_metadata, register_copilot_model_metadata,
    register_copilot_route_metadata,
};
pub use catalog_refresh::{ModelCatalogRefreshSummary, summarize_model_catalog_refresh};
pub use failover::{
    AutomaticFailoverEligibility, FailoverDecision, ProviderFailoverPrompt, SESSION_SAVE_FAILED,
    classify_failover_error_message, is_billing_exhausted_error_message,
    is_definitive_usage_exhaustion, is_provider_overload_message, parse_failover_prompt_message,
    parse_http_status_message,
};
pub use fallback_pick::{
    FallbackPickOptions, error_looks_like_credential_failure, model_generation_rank,
    pick_next_fallback_route, pick_next_fallback_route_with_options, rank_fallback_routes,
    route_pool_key, route_pool_key_for_provider,
};
pub use fingerprint::{log_provider_canonical_input, stable_hash_json, stable_hash_str};
pub use models::{
    ALL_CLAUDE_MODELS, ALL_OPENAI_MODELS, CHATGPT_WEB_MODEL, DEFAULT_CLAUDE_MODEL,
    DEFAULT_CONTEXT_LIMIT, DEFAULT_OPENAI_MODEL, ModelCapabilities, OPENAI_API_ONLY_PRO_MODELS,
    context_limit_for_model, context_limit_for_model_with_provider,
    context_limit_for_model_with_provider_and_cache, is_chatgpt_web_model, is_listable_model_name,
    is_model_picker_placeholder, is_openai_api_only_pro_model, normalize_chatgpt_web_model_label,
    normalize_copilot_model_name, provider_for_model as core_provider_for_model,
    provider_for_model_with_hint as core_provider_for_model_with_hint, provider_key_from_hint,
};
pub use reasoning::{
    ANTIGRAVITY_EFFORT_SUFFIXES, DEEPSEEK_SELECTABLE_EFFORTS, OPENAI_SELECTABLE_EFFORTS,
    OPENROUTER_SELECTABLE_EFFORTS, anthropic_selectable_efforts, antigravity_efforts_from_catalog,
    canonical_reasoning_effort, inferred_reasoning_efforts, reasoning_effort_rank,
    sort_reasoning_efforts, split_antigravity_model_effort,
};
pub use selection::{
    ActiveProvider, ProviderAvailability, auto_default_provider, cli_provider_arg_for_session_key,
    dedupe_model_routes, explicit_model_provider_prefix, fallback_sequence,
    model_name_for_provider, parse_provider_hint, provider_from_model_key, provider_key,
    provider_label, strip_own_model_prefix,
};

/// When to resume a turn that stopped on a subscription usage limit.
pub mod usage_limit_resume;

mod tasks;
pub use tasks::ProviderTask;

#[path = "lib_http_client.rs"]
mod http_client;
pub use http_client::shared_http_client;
pub use http_client::{JCODE_USER_AGENT, http_error_body};
pub use http_client::{fresh_http1_transport_client, fresh_transport_client};

mod route_method;
pub use route_method::ModelRouteApiMethod;
mod route_selection;
pub use route_selection::{
    RouteSelection, RuntimeKey, claude_code_api_method, claude_code_model_spec,
    grok_build_model_spec,
};

mod route_labels;
pub use route_labels::{
    model_route_metadata_is_recommended, model_route_provider_labels_match,
    model_route_provider_labels_related, model_route_provider_matches_key,
    normalize_model_route_provider_label,
};

mod route_pricing;
pub use route_pricing::{
    CHEAPNESS_REFERENCE_INPUT_TOKENS, CHEAPNESS_REFERENCE_OUTPUT_TOKENS, RouteBillingKind,
    RouteCheapnessEstimate, RouteCostConfidence, RouteCostSource,
};

#[cfg(test)]
mod saved_account_route_tests;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(test)]
mod catalog_snapshot_tests;

#[cfg(test)]
mod route_tests;
